// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for `src/dashboard/lifecycle.ts` — the sentences the sales and purchases panels tell.
 *
 * A row states where the slot is, never two stored values joined by a dot:
 * `` `${slot.status} · ${slot.release_state}` `` would render **"scheduled · none"** on the
 * ordinary purchase, because `status` never moves off its inserted literal in production and
 * `release_state` is `"none"` on every non-escrow sale. The assertions below pin three things,
 * one at a time:
 *
 *  1. A slot that has not started and a slot whose refusal window has closed read differently,
 *     so a buyer can tell "you have time" from "your time is up".
 *  2. The refusal deadline — the whole of D79, and the thing the checkout promises — shows
 *     before the window opens.
 *  3. The seller is told that a payout waits for the buyer's window on the ordinary lane too
 *     (D92), so "sold" never reads as "paid".
 *
 * Every window assertion is made at BOTH ends: a function that always said "still open" would
 * satisfy a suite that only asked about the state it broke on.
 */
import { describe, expect, it } from "vitest";

import {
  awaitsSettlement,
  purchaseState,
  saleState,
  slotPhase,
  slotState,
} from "./dashboard/lifecycle";
import type { SlotSummary } from "./server/my";

/** A one-hour slot. D79 gives a block under 8 hours a two-hour window, so it shuts at 18:00. */
const STARTS = "2026-09-04T15:00:00Z";
const ENDS = "2026-09-04T16:00:00Z";
const CLOSES = "2026-09-04T18:00:00Z";

const slot = (parts: Partial<SlotSummary> = {}): SlotSummary => ({
  id: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
  seller: "maya",
  amount_minor: 6_000,
  charged_minor: 6_300,
  currency: "USD",
  start_at: STARTS,
  end_at: ENDS,
  status: "scheduled",
  // The DEFAULT lane, as in `dashboard-refusal.test.ts` and for the same reason: escrow is the
  // exception, and a fixture that ships the exception is how the minority path became the only
  // one anybody tested.
  release_state: "none",
  release_at: null,
  refusal_closes_at: CLOSES,
  settled: true,
  settled_at: ENDS,
  ...parts,
});

const at = (iso: string) => new Date(iso);

describe("slotPhase", () => {
  it("places a slot against the clock, and says so rather than guessing when it cannot", () => {
    expect(slotPhase(slot(), at("2026-09-04T14:59:00Z"))).toBe("booked");
    expect(slotPhase(slot(), at("2026-09-04T15:30:00Z"))).toBe("running");
    expect(slotPhase(slot(), at("2026-09-04T16:00:00Z"))).toBe("ended");
    // The boundary belongs to the phase that has begun: at exactly the start it is running, not
    // still booked.
    expect(slotPhase(slot(), at(STARTS))).toBe("running");
    expect(slotPhase(slot({ start_at: "not a date" }), at(ENDS))).toBe("unknown");
  });
});

describe("purchaseState — the buyer's row", () => {
  it("names the refusal deadline BEFORE the window opens, which is when the buyer is deciding", () => {
    const before = purchaseState(slot(), at("2026-09-04T14:00:00Z"));
    expect(before.key).toBe("booked");
    expect(before.label).toBe("Booked");
    // The deadline, from the API's field. A row that printed the stored tokens would say
    // "scheduled · none" and nothing else at this instant, and this assertion would fail on it.
    expect(before.detail).toContain("2026-09-04 18:00 UTC");
    expect(before.detail).toContain("tell us");
  });

  it("distinguishes the two states the old row rendered identically", () => {
    const notStarted = purchaseState(slot(), at("2026-09-04T14:00:00Z"));
    const windowShut = purchaseState(slot(), at("2026-09-04T18:01:00Z"));
    // Same slot, same `status`, same `release_state` — the raw pair alone cannot tell them apart.
    // If these two ever read the same, the sentence has lost the distinction.
    expect(notStarted.status).toBe(windowShut.status);
    expect(notStarted.releaseState).toBe(windowShut.releaseState);
    expect(windowShut.key).toBe("stands");
    expect(windowShut.label).toBe("Sale stands");
    expect(windowShut.detail).toContain("closed");
    expect(windowShut.detail).not.toBe(notStarted.detail);
  });

  it("says the slot is running while it runs", () => {
    const now = purchaseState(slot(), at("2026-09-04T15:30:00Z"));
    expect(now.key).toBe("running");
    expect(now.detail).toContain("2026-09-04 16:00 UTC");
  });

  it("calls for the buyer inside the window without restating the gate's own deadline", () => {
    const open = purchaseState(slot(), at("2026-09-04T17:00:00Z"));
    expect(open.key).toBe("refusable");
    expect(open.label).toBe("Waiting on you");
    // Read on a live stack, this line and the gate box under it printed the same stamp two lines
    // apart. The deadline belongs beside the control it bounds, so this sentence does not repeat
    // it — the one state in the file that omits it, and the reason is here so it is not "fixed".
    expect(open.detail).not.toContain("18:00");
    // The control: the deadline has not simply stopped being computed. The state one hour EARLIER
    // — before the window opens — still names it, which is where the buyer is deciding.
    expect(purchaseState(slot(), at("2026-09-04T14:00:00Z")).detail).toContain("2026-09-04 18:00");
  });

  it("calls for the buyer on an open escrow gate once the slot has ended", () => {
    // The gate outranks the phase — but only after the hour exists. Spec 015 FR032: the
    // confirmation/refusal control is unavailable before `end_at`, on this lane too.
    const gate = purchaseState(
      slot({ release_state: "pending", release_at: CLOSES }),
      at("2026-09-04T16:01:00Z"),
    );
    expect(gate.key).toBe("awaiting-answer");
    expect(gate.detail).toContain("held");
  });

  /**
   * 🔴 Before the slot ends, an open escrow gate is a BOOKING, not a question.
   *
   * The row must not read "Waiting on you — Confirm to pay the seller now" from the moment the
   * buyer paid with a Confirm button that FR032's clock gate refuses (409) — the click would render the raw problem document into the panel. The honest state was
   * available the whole time and is what shows now.
   */
  it("reads an escrow purchase as Booked before its slot has ended", () => {
    const early = purchaseState(
      slot({ release_state: "pending", release_at: CLOSES }),
      at("2026-09-04T14:00:00Z"),
    );
    expect(early.key).toBe("booked");
    expect(early.detail).toContain("This time is yours and it is paid for");
    // The control: it still tells the buyer the refusal exists, BEFORE it opens — which is the
    // whole reason that sentence is written there rather than only on the gate.
    expect(early.detail).toContain("you can tell us after it ends");
  });

  it("renders each terminal state as itself, and promises nothing the code does not do", () => {
    const released = purchaseState(slot({ release_state: "released" }), at(CLOSES));
    expect(released.key).toBe("released");
    // The e2e holds this word on the panel after a Confirm; it is also simply what happened.
    expect(released.label.toLowerCase()).toContain("released");

    const refused = purchaseState(slot({ release_state: "disputed" }), at(CLOSES));
    expect(refused.key).toBe("refused");
    expect(refused.detail).toContain("not paid");
    // 🛑 The money coming back (D76's refund for a refused slot) is NOT built. A refusal
    // freezes the transfer; it does not return the charge. This assertion is the guard against a
    // future copy edit quietly promising the refund.
    expect(refused.detail).not.toMatch(/refund|back on your card|returned to you/i);

    expect(purchaseState(slot({ release_state: "refunded" }), at(CLOSES)).key).toBe("refunded");
  });

  // Spec 033: a block whose capture was declined is `void`. Terminal at every
  // clock, like `refunded`, and it never says money moved — before its start too, where the
  // clock alone would read "Booked" (the control: the same row `none` reads "Booked").
  it("names a declined block as not paid, at every clock, on both sides", () => {
    for (const when of ["2026-09-04T14:00:00Z", "2026-09-04T15:30:00Z", CLOSES]) {
      const bought = purchaseState(slot({ release_state: "void" }), at(when));
      const sold = saleState(slot({ release_state: "void" }), at(when));
      expect([bought.key, sold.key]).toEqual(["void", "void"]);
      expect(bought.detail).toContain("Nothing was charged");
      expect(sold.detail).toContain("nothing will be paid out");
    }
    expect(purchaseState(slot({ release_state: "none" }), at("2026-09-04T14:00:00Z")).key).toBe(
      "booked",
    );
  });

  it("omits the deadline instead of inventing one when the API did not state it", () => {
    // `refusal_closes_at` is `null` when the row's own timestamps did not parse server-side. D79's
    // 2 h / 24 h is a ruling: a page that filled the gap by computing it would be a second
    // definition of a ruled number.
    const quiet = purchaseState(slot({ refusal_closes_at: null }), at("2026-09-04T14:00:00Z"));
    expect(quiet.detail).not.toContain("until");
    // The control: with the field present, the same instant DOES carry a deadline — so the
    // assertion above cannot pass merely because nothing renders a deadline at all.
    expect(purchaseState(slot(), at("2026-09-04T14:00:00Z")).detail).toContain("until");
  });

  it("says so when it cannot read the dates, rather than calling a NaN 'booked'", () => {
    const broken = purchaseState(slot({ start_at: "", end_at: "" }), at(ENDS));
    expect(broken.key).toBe("unknown");
    expect(broken.detail).toContain("cannot read");
  });
});

describe("saleState — the seller's row", () => {
  it("tells the seller the payout waits for the buyer's window, on the ORDINARY lane", () => {
    // The fact the sales panel never carried. `release_state` is `"none"` here — no escrow — and
    // the transfer is still due only at the refusal window's close (D92).
    const booked = saleState(slot(), at("2026-09-04T14:00:00Z"));
    expect(booked.key).toBe("booked");
    expect(booked.detail).toContain("2026-09-04 18:00 UTC");
    expect(booked.detail).toMatch(/payout waits/i);
  });

  it("holds the sale with the buyer while the window is open, and lets it stand after", () => {
    const open = saleState(slot(), at("2026-09-04T17:00:00Z"));
    expect(open.key).toBe("refusable");
    expect(open.label).toBe("With the buyer");
    const shut = saleState(slot(), at("2026-09-04T18:01:00Z"));
    expect(shut.key).toBe("stands");
    expect(shut.detail).toContain("without a refusal");
  });

  it("does not tell the seller the buyer's escrow deadline twice", () => {
    // The row itself already renders "silence releases at <stamp>" from `release_at`, and an e2e
    // holds that sentence. A second stamp in the detail line would be the same fact twice, and
    // the two copies would be free to disagree.
    //
    // Read AFTER the slot has ended, not at `STARTS`: before the hour has happened, a read would
    // pin the very divergence below — "With the buyer" is not true of a sale whose time has not
    // been delivered yet.
    const pending = saleState(slot({ release_state: "pending", release_at: CLOSES }), at(ENDS));
    expect(pending.key).toBe("awaiting-answer");
    expect(pending.detail).not.toContain("18:00");
  });

  /**
   * 🔴 **One escrowed sale must not read differently to its two sides.**
   *
   * The BUYER has an opening edge: before `end_at` their row falls through to Booked or
   * Happening now, because `service::confirm_release` refuses a slot that has not happened. A
   * seller's half branching on `release_state` alone would, for the same slot at the same instant,
   * have the buyer read **"Booked"** and the seller read **"With the buyer — this settles when the
   * buyer confirms"**, about an hour nobody has delivered yet.
   *
   * The seller keeps the deadline they are owed: the `booked` copy already names the refusal
   * window before it opens, which is the whole reason that sentence is written there.
   */
  it("tells an escrow seller what the BUYER is told, before the slot has ended", () => {
    const escrowed = slot({ release_state: "pending", release_at: CLOSES });

    const beforeStart = saleState(escrowed, at("2026-09-04T14:00:00Z"));
    expect(beforeStart.key).toBe("booked");
    expect(beforeStart.label).not.toBe("With the buyer");
    // …and it still names the window, so this is the right sentence and not merely a different
    // one. Without this the test could pass on a row that tells the seller nothing at all.
    expect(beforeStart.detail).toMatch(/payout waits/i);

    const during = saleState(escrowed, at("2026-09-04T15:30:00Z"));
    expect(during.key).toBe("running");

    // **The control.** One minute the other side of `end_at`, the escrow state IS reached — so
    // the two verdicts above are the clock, not a branch that stopped answering.
    expect(saleState(escrowed, at("2026-09-04T16:01:00Z")).key).toBe("awaiting-answer");
  });

  it("reads differently from the buyer's row for the identical slot", () => {
    // The regression this guards: one neutral sentence for both sides. "Waiting on you" is true
    // for exactly one of the two people looking at an open refusal window.
    const now = at("2026-09-04T17:00:00Z");
    expect(slotState(slot(), "buyer", now).label).toBe("Waiting on you");
    expect(slotState(slot(), "seller", now).label).toBe("With the buyer");
  });
});

describe("no internal identifier reaches a reader", () => {
  /** `(D34)`, `(spec 003 US4.2)`, `(doc 06 §8)` — the shapes an internal citation renders as. */
  const CITATION = /\((?:D\d{1,3}(?:[ .§][^)]*)?|spec \d{3}[^)]*|doc \d+[^)]*|US\d+\.\d+)\)/;

  it("is not in any sentence this module produces", () => {
    const states = [
      "none",
      "pending",
      "released",
      "disputed",
      "refunded",
      "void",
      "bogus",
      // Every phase, so a citation hiding in one branch cannot pass because another was sampled.
    ].flatMap((release_state) =>
      ["2026-09-04T14:00:00Z", "2026-09-04T15:30:00Z", "2026-09-04T17:00:00Z", CLOSES].flatMap(
        (when) => [
          purchaseState(slot({ release_state }), at(when)),
          saleState(slot({ release_state }), at(when)),
        ],
      ),
    );
    expect(states.length).toBeGreaterThan(30);
    for (const state of states) {
      expect(`${state.label} ${state.detail}`).not.toMatch(CITATION);
    }
    // The control. Without it a green result would also be what a regex that matches nothing
    // produces — the failure mode a "no identifiers found" assertion is most likely to have.
    expect("Boards disclose that rank is paid (D34).").toMatch(CITATION);
    expect("the cap is disclosed (spec 003 US4.2).").toMatch(CITATION);
    // And it must not fire on ordinary parenthetical prose, or the guard would be unusable.
    expect("Paused (nothing is buyable).").not.toMatch(CITATION);
  });
});

describe("awaitsSettlement", () => {
  it("is true for a paid block not yet settled, and false once settled", () => {
    expect(awaitsSettlement(slot({ settled: false, release_state: "none" }))).toBe(true);
    expect(awaitsSettlement(slot({ settled: true, release_state: "released" }))).toBe(false);
  });

  // A declined block must not read "Nothing was charged" and, under it, "Your payment is still
  // settling": a void block's settled_at is cleared on purpose (spec 033 FR-011), and nothing of
  // it will ever settle.
  it("is false for a voided block, which nobody paid for", () => {
    expect(awaitsSettlement(slot({ settled: false, release_state: "void" }))).toBe(false);
  });
});

describe("a trial's row (spec 040)", () => {
  const trial = (parts: Partial<SlotSummary> = {}) =>
    slot({ trial_application_id: "01JTR1A1", refusal_closes_at: null, ...parts });
  const BEFORE = at("2026-09-04T14:00:00Z");

  it("offers neither side a window to refuse in, where an ordinary booking does", () => {
    expect(purchaseState(trial(), BEFORE).detail).toBe(
      "Your trial is paid for. It starts 2026-09-04 15:00 UTC.",
    );
    expect(purchaseState(trial(), BEFORE).detail).not.toContain("tell us");
    expect(saleState(trial(), BEFORE).detail).toContain("A trial you approved is paid for.");
    // The control: the same slot, sold as an ordinary booking.
    expect(purchaseState(slot(), BEFORE).detail).toContain("tell us");
  });

  it("runs and ends like any other hour", () => {
    expect(purchaseState(trial(), at("2026-09-04T15:30:00Z")).key).toBe("running");
    expect(purchaseState(trial(), at("2026-09-04T16:00:00Z")).detail).toBe("This trial has ended.");
    expect(saleState(trial(), at("2026-09-04T16:00:00Z")).detail).toContain("Your Wallet");
  });

  it("says who cancelled it and where the fee went", () => {
    const cancelled = trial({ release_state: "refunded" });
    expect(purchaseState(cancelled, BEFORE).detail).toBe(
      "The seller cancelled this trial before it started, and your fee was refunded.",
    );
    expect(saleState(cancelled, BEFORE).label).toBe("Cancelled");
  });

  it("reads a declined payment like any other booking's", () => {
    const declined = { release_state: "void" } as const;
    expect(purchaseState(trial(declined), BEFORE)).toEqual(
      purchaseState(slot({ ...declined, refusal_closes_at: null }), BEFORE),
    );
  });
});

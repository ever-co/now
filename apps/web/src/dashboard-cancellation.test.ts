// SPDX-License-Identifier: Apache-2.0
/**
 * Whether the buyer is offered the cancellation D74 §2.10 gives them.
 *
 * ## What is actually at stake in each direction
 *
 * Hiding it wrongly costs the buyer an easy exit: they wait the block out and use the refusal
 * window instead, which puts a refusal on the seller's record for something the ruling calls free
 * and no-fault. Showing it wrongly costs more — a button that answers 409 at the moment somebody
 * needs it. So every branch here fails closed, and the tests assert that rather than assuming it.
 *
 * ## The boundary is shared with the API on purpose
 *
 * Strictly before `start_at`; equality is expired. The API decides for real, under a row lock,
 * against `clock_timestamp()` (spec 015 FR-007) — this only decides whether to offer. They use the
 * same rule so the two cannot disagree about the instant itself, and the equality case is asserted
 * here for the same reason it is enforced there.
 */

import { describe, expect, it } from "vitest";

import { cancelState } from "./dashboard/cancellation";
import type { SlotSummary } from "./server/my";

const START = "2026-09-20T12:00:00Z";

/** A purchase on the escrow lane, not yet started, gate still open. */
function slot(extra: Partial<SlotSummary> = {}): SlotSummary {
  return {
    id: "01M2H4TQ9PHPPRYJ0KNNBKJDB6",
    seller: "ada",
    amount_minor: 6_000,
    charged_minor: 6_300,
    currency: "USD",
    start_at: START,
    end_at: "2026-09-20T13:00:00Z",
    status: "scheduled",
    release_state: "pending",
    release_at: "2026-09-20T15:00:00Z",
    ...(extra as Record<string, unknown>),
  } as SlotSummary;
}

const at = (iso: string) => new Date(iso);

describe("offering the buyer their cancellation", () => {
  it("is offered while the block is still ahead", () => {
    expect(cancelState(slot(), at("2026-09-20T11:59:00Z"))).toBe("open");
    // Hours ahead, and a second ahead, are the same answer.
    expect(cancelState(slot(), at("2026-09-19T09:00:00Z"))).toBe("open");
    expect(cancelState(slot(), at("2026-09-20T11:59:59Z"))).toBe("open");
  });

  // 🔑 D74 §2.10 is "free before slot start, none after", and FR-007 makes equality expired.
  // A boundary that admitted the start instant would let a cancellation land on the same moment
  // the block became the seller's to sit through.
  it("is NOT offered at the start instant itself", () => {
    expect(cancelState(slot(), at(START))).toBe("closed");
  });

  it("is not offered once the block has started", () => {
    expect(cancelState(slot(), at("2026-09-20T12:00:01Z"))).toBe("closed");
    expect(cancelState(slot(), at("2026-09-21T09:00:00Z"))).toBe("closed");
  });

  it("is not offered on a sale that has already been answered", () => {
    const early = at("2026-09-19T09:00:00Z");
    for (const state of ["released", "disputed", "refunded"]) {
      expect(cancelState(slot({ release_state: state }), early), state).toBe("closed");
    }
    // The control: the same slot at the same moment, with a gate that IS still open.
    expect(cancelState(slot({ release_state: "pending" }), early)).toBe("open");
    expect(
      cancelState(slot({ release_state: "none", release_at: "2026-09-20T15:00:00Z" }), early),
    ).toBe("open");
  });

  // The settle-at-sale lane pays the seller at the moment of sale, so cancelling would need a
  // credit reversal that does not exist. The API refuses it; offering the control anyway would
  // only move where the buyer hears "no".
  it("is not offered on a sale that already paid the seller", () => {
    expect(cancelState(slot({ release_at: null }), at("2026-09-19T09:00:00Z"))).toBe("closed");
  });

  it("fails closed on a date it cannot read", () => {
    const early = at("2026-09-19T09:00:00Z");
    expect(cancelState(slot({ start_at: "" }), early)).toBe("closed");
    expect(cancelState(slot({ start_at: "not a timestamp" }), early)).toBe("closed");
  });

  // Every "closed" above must be attributable to the thing it names. This asserts that the base
  // fixture is genuinely open, so none of them passed because the fixture was closed anyway.
  it("has a fixture that is actually open, or none of the refusals above mean anything", () => {
    expect(cancelState(slot(), at("2026-09-19T09:00:00Z"))).toBe("open");
  });
});

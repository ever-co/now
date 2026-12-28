// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for `src/dashboard/refusal.ts` — the one predicate deciding whether a buyer is still
 * allowed to say the time was not given.
 *
 * It exists because the answer was hard-coded as `release_state === "pending"` in two places, and
 * `"pending"` is the ESCROW gate: a seller opt-in that defaults off, absent from 53 of the 60
 * slots in the seeded corpus. So the surfaces hid the refusal from the buyer the checkout had
 * just promised it to. These tests hold both lanes and both ends of the window, because a
 * predicate that only ever said "open" would satisfy a suite that only tested the case it broke.
 */
import { describe, expect, it } from "vitest";

import { gateOffer, refusalDeadlineAhead, refusalIsOpen, refusalState } from "./dashboard/refusal";
import type { SlotSummary } from "./server/my";

/** 16:00 UTC is the slot's end; a one-hour block gives D79 two hours, so it shuts at 18:00. */
const ENDS = "2026-09-04T16:00:00Z";
const CLOSES = "2026-09-04T18:00:00Z";

const slot = (parts: Partial<SlotSummary> = {}): SlotSummary => ({
  id: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
  seller: "maya",
  amount_minor: 6_000,
  charged_minor: 6_300,
  currency: "USD",
  start_at: "2026-09-04T15:00:00Z",
  end_at: ENDS,
  status: "done",
  // The DEFAULT lane. Escrow is the exception, and writing the exception into the base fixture is
  // exactly how the minority path became the only one anybody tested.
  release_state: "none",
  release_at: null,
  refusal_closes_at: CLOSES,
  settled: true,
  settled_at: ENDS,
  ...parts,
});

const at = (iso: string) => new Date(iso);

describe("whether the buyer may still refuse", () => {
  it("opens the ordinary, non-escrow purchase between the slot's end and D79's close", () => {
    expect(refusalState(slot(), at("2026-09-04T16:01:00Z"))).toBe("open");
    expect(refusalState(slot(), at("2026-09-04T17:59:00Z"))).toBe("open");
    // Both boundaries are inclusive, matching `service::dispute_release`, which refuses on
    // `now < end` and `now > closes` rather than on the endpoints themselves.
    expect(refusalState(slot(), at(ENDS))).toBe("open");
    expect(refusalState(slot(), at(CLOSES))).toBe("open");
  });

  it("stays shut before the slot has ended and after the window has closed", () => {
    // Time that has not happened cannot be refused (D76 consequence 1) — and offering the control
    // here would offer one the API answers 409 to.
    expect(refusalState(slot(), at("2026-09-04T15:59:00Z"))).toBe("closed");
    expect(refusalState(slot(), at("2026-09-04T18:01:00Z"))).toBe("closed");
  });

  it("offers Confirm AND Dispute on an escrowed gate inside the window", () => {
    // `pending` means the gate is still holding the seller's settle, and inside D79's window
    // both controls are live.
    const escrowed = slot({ release_state: "pending", release_at: CLOSES });
    expect(refusalState(escrowed, at("2026-09-04T16:01:00Z"))).toBe("pending");
    expect(gateOffer(escrowed, at("2026-09-04T16:01:00Z"))).toEqual({
      confirm: null,
      dispute: null,
    });
  });

  /**
   * 🔴 **The closing edge belongs to ONE of the two controls.**
   *
   * Asserting `"pending"` fifteen hours past the close under a NAME saying "Confirm AND
   * Dispute" would be wrong. The rationale for it is true — the confirmation has no closing
   * edge, because saying "yes, I got it" late is agreeing with what already happened — but it
   * is a rationale about Confirm, and it cannot license Dispute, which does close:
   * `service::dispute_release` refuses on `now > closes` with "the window to tell us the time
   * was not given closed at …". So such a row would offer a **dead control**, the same defect
   * an offer before the opening edge would be, at the other end of the same window.
   *
   * So the test keeps the half the rationale is right about: Confirm survives.
   */
  it("drops Dispute past the close and keeps Confirm, on the escrow lane", () => {
    const escrowed = slot({ release_state: "pending", release_at: CLOSES });

    // AT the close, both still stand — the API refuses on `now > closes`, not at it.
    expect(gateOffer(escrowed, at(CLOSES))).toEqual({ confirm: null, dispute: null });

    // One minute after, and fifteen hours after: Dispute is refused for a NAMED reason, and
    // Confirm is untouched. The reason matters — "window-closed" is the API's own guard, and a
    // bare `false` here would not distinguish it from a row whose dates would not parse.
    for (const when of ["2026-09-04T18:01:00Z", "2026-09-05T09:00:00Z"]) {
      expect(gateOffer(escrowed, at(when))).toEqual({ confirm: null, dispute: "window-closed" });
      expect(refusalState(escrowed, at(when))).toBe("confirm-only");
      expect(refusalIsOpen(escrowed, at(when))).toBe(false);
    }
  });

  it("drops BOTH past the close on the ordinary lane, because Confirm was never offered", () => {
    // The asymmetry is not "Confirm always survives" — it is that Confirm has no CLOCK edge.
    // On the `none` lane `service::confirm_release` refuses at every instant (there is no held
    // settle to release), so past the close this row has nothing at all. Without this case the
    // suite could not tell "Confirm survives the clock" from "Confirm always survives".
    expect(gateOffer(slot(), at("2026-09-04T18:01:00Z"))).toEqual({
      confirm: "no-gate",
      dispute: "window-closed",
    });
    expect(refusalState(slot(), at("2026-09-04T18:01:00Z"))).toBe("closed");
  });

  it("separates the DEADLINE from the CONTROL", () => {
    // "Silence releases the money at 18:00" is true and worth saying at 14:00, while the slot
    // is still running and no control is offered — and stops being true at 19:00. The control
    // predicate is false at BOTH of those instants, so a surface that rendered the sentence
    // from the control would drop a deadline the buyer was promised at checkout.
    const escrowed = slot({ release_state: "pending", release_at: CLOSES });
    expect(refusalDeadlineAhead(escrowed, at("2026-09-04T14:00:00Z"))).toBe(true);
    expect(refusalIsOpen(escrowed, at("2026-09-04T14:00:00Z"))).toBe(false);
    // …and past the close both are false, which is what makes the pair a distinction rather
    // than one predicate wearing two names.
    expect(refusalDeadlineAhead(escrowed, at("2026-09-04T19:00:00Z"))).toBe(false);
    expect(refusalIsOpen(escrowed, at("2026-09-04T19:00:00Z"))).toBe(false);
    // A row with no stated close has no deadline to name, the same way it gets no control.
    expect(refusalDeadlineAhead(slot({ refusal_closes_at: null }), at(ENDS))).toBe(false);
  });

  /**
   * 🔴 **Before the slot ends there is nothing to answer, on EITHER lane.**
   *
   * This branch does not skip the clock, whatever the argument that "Confirm has no
   * window". Spec 015 FR032 says the confirmation/refusal control must be unavailable before
   * `end_at`, and with `service::confirm_release` enforcing it, a row that skipped it would offer a **dead
   * control**: clicking Confirm on a slot that had not happened answered `409` and the page
   * rendered the problem document into the panel — a raw `{"code":"invalid", …}` beside a sentence
   * still asking whether the hour had been given. `e2e/dashboard.spec.ts` caught it; preflight
   * could not, because the e2e suite is not in it.
   *
   * The control below is the important half: the row does not go blank, it falls through to
   * "Booked", which already names the refusal window before it opens.
   */
  it("offers nothing on an escrowed gate before the slot has ended", () => {
    const escrowed = slot({ release_state: "pending", release_at: CLOSES });
    // One minute before the end, and an hour before: both shut.
    expect(refusalState(escrowed, at("2026-09-04T15:59:00Z"))).toBe("closed");
    expect(refusalState(escrowed, at("2026-09-04T15:00:00Z"))).toBe("closed");
    // The control: one minute the other side of the same edge, it opens — so the refusal above is
    // the clock and not a predicate that stopped answering.
    expect(refusalState(escrowed, at("2026-09-04T16:01:00Z"))).toBe("pending");
  });

  it("withholds the control rather than guessing when `end_at` is unreadable", () => {
    // Same failure direction as a missing `refusal_closes_at`: a row whose dates cannot be read
    // offers nothing, on either lane, rather than offering a button the API will refuse.
    for (const state of ["pending", "none"]) {
      const broken = slot({ release_state: state, end_at: "not-a-date", release_at: CLOSES });
      expect(refusalState(broken, at("2026-09-04T16:01:00Z"))).toBe("closed");
    }
  });

  it("offers nothing once the sale has been answered", () => {
    for (const state of ["released", "disputed", "refunded"]) {
      expect(refusalState(slot({ release_state: state }), at("2026-09-04T16:01:00Z"))).toBe(
        "closed",
      );
    }
    // The known-good control: the same instant, the same fixture, unanswered — open. So the four
    // "closed" verdicts above are about the state and not about a clock that shuts everything.
    expect(refusalState(slot(), at("2026-09-04T16:01:00Z"))).toBe("open");
  });

  it("offers nothing when the server did not state the close, rather than deriving one", () => {
    // D79's 2 h / 24 h is a ruling. A page that computed it would be a second definition of it,
    // and the direction it would eventually disagree in is a control the API refuses. Absent
    // window, absent control.
    expect(refusalState(slot({ refusal_closes_at: null }), at("2026-09-04T16:01:00Z"))).toBe(
      "closed",
    );
    expect(
      refusalState(slot({ refusal_closes_at: "not a date" }), at("2026-09-04T16:01:00Z")),
    ).toBe("closed");
    // The field ABSENT, not null — a row served by an API build from before it existed. Destructured
    // away rather than set to `undefined`, because `exactOptionalPropertyTypes` correctly refuses
    // to call those the same thing, and the wire case is absence.
    const { refusal_closes_at: _absent, ...noWindow } = slot();
    expect(refusalState(noWindow, at("2026-09-04T16:01:00Z"))).toBe("closed");
  });

  it("reads `refusal_closes_at`, never `release_at`", () => {
    // The two are the same instant on the escrow lane, which is precisely how a surface ends up
    // reading the wrong one and never noticing. A non-escrow row carries a null `release_at` and
    // a real close; if the predicate read `release_at` this would be "closed".
    expect(refusalIsOpen(slot({ release_at: null }), at("2026-09-04T17:00:00Z"))).toBe(true);
  });
});

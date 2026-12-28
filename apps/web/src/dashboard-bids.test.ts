// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the bids panel's brain (`src/dashboard/bids.ts`) — a bid row in, a view row out.
 *
 * The property that matters most here is a NEGATIVE one, and it is easy to break by being
 * helpful: **this module never composes a sentence about money.** `money_state` arrives from the
 * API already worded, because the server is the only side that has read the movement's
 * `ever_now_rail_call` row. A view layer that fell back to "your refund is on its way" when the field
 * was null would be inventing the one fact the whole lane exists to avoid inventing — and it
 * would do it exactly in the case where the server, having looked, declined to claim anything.
 *
 * So `moneyState` is passed through or left null, and the panel renders a different branch for
 * null. The control for that absence is the test below it: the same row WITH a sentence carries
 * it verbatim, so the null is a decision rather than a field this module never populates.
 */
import { describe, expect, it } from "vitest";

import { type BidView, bidViews } from "./dashboard/bids";
import type { BidSummary } from "./server/my";

function bid(parts: Partial<BidSummary> & { id: string }): BidSummary {
  const base: Omit<BidSummary, "id"> = {
    seller: "maya",
    amount_minor: 7_000,
    charged_minor: 7_350,
    currency: "USD",
    outcome: "outbid",
    placed_at: "2026-09-01T12:00:00Z",
    round_status: "open",
    scheduled_close: "2026-09-01T14:00:00Z",
    slot_id: null,
    money_state: "Your refund of $73.50 has reached the card you paid with.",
    money_position: "settled",
    rebid_minor: 9_450,
  };
  return { ...base, ...parts };
}

/** The single view a one-bid fixture produces — asserted to exist rather than assumed. */
function only(bids: readonly BidSummary[]): BidView {
  const views = bidViews(bids);
  expect(views).toHaveLength(1);
  const view = views[0];
  if (!view) throw new Error("bidViews dropped the only row it was given");
  return view;
}

describe("bidViews", () => {
  it("renders an outbid row with the money sentence the API wrote", () => {
    const view = only([bid({ id: "b1" })]);

    expect(view.state).toBe("outbid");
    expect(view.stateLabel).toBe("Outbid");
    expect(view.moneyState).toBe("Your refund of $73.50 has reached the card you paid with.");
    expect(view.moneyPosition).toBe("settled");
    // The bid, and separately what was actually charged for it — a buyer checking a statement is
    // looking for the charge, not the bid.
    expect(view.amount).toBe("$70.00");
    expect(view.charged).toBe("$73.50");
  });

  it("offers a one-tap rebid on an open round, quoting the server's own increment", () => {
    const view = only([bid({ id: "b1" })]);

    expect(view.rebid).not.toBeNull();
    expect(view.rebid?.minor).toBe(9_450);
    expect(view.rebid?.display).toBe("$94.50");
    expect(view.rebid?.seller).toBe("maya");
  });

  it("offers no rebid once the round has closed, whatever the bid says", () => {
    const settled = only([bid({ id: "b1", round_status: "settled" })]);
    const lapsed = only([bid({ id: "b2", round_status: "lapsed" })]);

    expect(settled.rebid).toBeNull();
    expect(lapsed.rebid).toBeNull();
    // The money sentence is still there: a closed round does not stop a buyer needing to know
    // where their money went.
    expect(settled.moneyState).not.toBeNull();
  });

  it("offers no rebid on a bid that is still leading — there is nothing to retake", () => {
    const view = only([
      bid({ id: "b1", outcome: "leading", money_state: null, money_position: null }),
    ]);

    expect(view.state).toBe("leading");
    expect(view.stateLabel).toBe("Leading");
    expect(view.rebid).toBeNull();
  });

  it("labels a won bid and a losing one in words a buyer reads, not the API's", () => {
    const won = only([
      bid({ id: "b1", outcome: "won", slot_id: "01JSLOT", money_state: null, rebid_minor: null }),
    ]);
    expect(won.state).toBe("won");
    expect(won.stateLabel).toBe("Won");
    expect(won.rebid).toBeNull();
    // The booking the bid became. `slot_id` was on the wire and unread, so the one row a buyer
    // has to act on — a won bid is a purchase with a refusal window running — was the only row
    // with nowhere to go.
    expect(won.wonSlot).toBe("01JSLOT");

    const lost = only([
      bid({ id: "b2", outcome: "rejected", round_status: "settled", rebid_minor: null }),
    ]);
    expect(lost.state).toBe("rejected");
    // "rejected" is the API's word for a bid that never led. It is not a thing to show a person.
    expect(lost.stateLabel).toBe("Not accepted");
    // The control on the link above: a bid that won nothing carries no booking link, even when a
    // `slot_id` somehow rides along. Without this, a `wonSlot` that simply passed `slot_id`
    // through unconditionally would pass the assertion in the won case and put a dead link on
    // every outbid row.
    expect(lost.wonSlot).toBeNull();
    expect(only([bid({ id: "b3", outcome: "outbid", slot_id: "01JSLOT" })]).wonSlot).toBeNull();
  });

  /**
   * **The rule, as an assertion.** A null `money_state` renders as null and is never replaced by
   * a cheerful default. This is the case where the server declined to claim anything, and a view
   * layer that filled the gap would be manufacturing the exact sentence the lane forbids.
   */
  it("never invents a money sentence the server declined to write", () => {
    const view = only([bid({ id: "b1", money_state: null, money_position: null })]);

    expect(view.moneyState).toBeNull();
    expect(view.moneyPosition).toBeNull();
    // Nothing anywhere on the row claims a movement.
    const text = JSON.stringify(view).toLowerCase();
    for (const claim of ["refund", "released", "on its way", "reached"]) {
      expect(text).not.toContain(claim);
    }
  });

  /**
   * **The control for the test above.** Every assertion in it would hold on a module that dropped
   * `money_state` on the floor for every row. The same bid WITH a sentence must carry it through
   * byte for byte — which is what makes the null a decision rather than a dead field.
   */
  it("carries a present money state through untouched", () => {
    const sentence = "Your refund of $73.50 could not be returned to the card you paid with.";
    const view = only([bid({ id: "b1", money_state: sentence, money_position: "failed" })]);

    expect(view.moneyState).toBe(sentence);
    expect(view.moneyPosition).toBe("failed");
  });

  it("states a missing charge as null rather than as zero", () => {
    const view = only([bid({ id: "b1", charged_minor: null })]);

    // A bid placed before the charge was recorded has no charge on record. "$0.00" would be a
    // claim about money; null is the absence it actually is.
    expect(view.charged).toBeNull();
    expect(view.amount).toBe("$70.00");
  });

  it("orders newest first, because a bids panel is read from the top", () => {
    const views = bidViews([
      bid({ id: "old", placed_at: "2026-09-01T09:00:00Z" }),
      bid({ id: "new", placed_at: "2026-09-01T18:00:00Z" }),
      bid({ id: "mid", placed_at: "2026-09-01T12:00:00Z" }),
    ]);

    expect(views.map((view) => view.key)).toEqual(["new", "mid", "old"]);
  });

  it("is empty for an account that has never bid", () => {
    expect(bidViews([])).toEqual([]);
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * What the payouts desk says, in every standing the rail can report.
 *
 * ## The two things worth testing here, and they are not "does it render"
 *
 * **1. The rail's sentences survive untouched.** `disabled_reason` and `requirements_due` are the
 * RAIL's words about the rail's own decision. If this module ever paraphrases one, the seller
 * gets told something about their own money that stops being true the day the rail changes its
 * mind — and nothing else in the system would catch it. So the verbatim cases assert the exact
 * string, including a deliberately odd one that no paraphrase would preserve.
 *
 * **2. `state` and `payouts_enabled` are allowed to disagree, and the disagreement is the
 * dangerous case.** An account can be `state: "enabled"` — onboarding finished, details accepted
 * — while the rail has `payouts_enabled: false` because something is under review. Reading only
 * `state` there produces "Your payouts are set up" over money that is not moving, which the
 * seller discovers when it fails to arrive. That pairing gets its own test.
 *
 * The sentences are asserted by what they must and must not CONTAIN rather than by equality:
 * this is copy, it will be revised, and a test that pins every word makes the revision the test's
 * business. What it must never do is claim the money can move when it cannot.
 */

import { describe, expect, it } from "vitest";

import {
  earningWithNowhereToGo,
  guardClause,
  type PayoutStanding,
  type PayoutState,
  payoutDesk,
} from "./dashboard/payouts";

/** A standing in the given state, with the rail's fields at their ordinary values. */
function standing(state: PayoutState, extra: Partial<PayoutStanding> = {}): PayoutStanding {
  return {
    state,
    payouts_enabled: state === "enabled",
    details_submitted: state === "enabled" || state === "restricted",
    requirements_due: [],
    disabled_reason: null,
    tier: 0,
    guard_hours: 24,
    held_by: "the payment rail, in an account you own. Ever Now never holds your money",
    ...extra,
  };
}

describe("the payouts desk", () => {
  it("offers the door to a seller who has never opened it", () => {
    const desk = payoutDesk(standing("none"));
    expect(desk.canReceive).toBe(false);
    expect(desk.action?.kind).toBe("start");
    expect(desk.action?.label).toBe("Set up payouts");
    // The promise in D2, at the moment the seller decides whether to trust the form.
    expect(desk.detail).toContain("Ever Now never holds your money");
    // And the reassurance that matters most: not setting this up has not lost them anything.
    expect(desk.detail).toContain("counted");
  });

  it("tells a seller who finished that nothing is being asked of them", () => {
    const desk = payoutDesk(standing("enabled"));
    expect(desk.canReceive).toBe(true);
    expect(desk.action).toBeNull();
    expect(desk.detail).toContain("a day after the sale settles");
  });

  // 🔑 THE CASE THE WHOLE MODULE EXISTS FOR. `state` says finished; the rail says money is not
  // moving. Trusting `state` alone prints "Your payouts are set up" over a stopped account.
  it("does NOT claim a seller is set up when the rail has stopped their payouts", () => {
    const desk = payoutDesk(
      standing("enabled", {
        payouts_enabled: false,
        disabled_reason: "we are reviewing this account before sending further payouts",
      }),
    );
    expect(desk.canReceive).toBe(false);
    expect(desk.headline).not.toContain("set up");
    expect(desk.headline.toLowerCase()).toContain("paused");
    // Verbatim, because it is the rail's decision and the rail's wording.
    expect(desk.detail).toBe("we are reviewing this account before sending further payouts");
    expect(desk.action?.kind).toBe("fix");
  });

  it("prints the rail's own reason when it is restricted, exactly as the rail wrote it", () => {
    // Deliberately odd: no paraphrase, summary or sentence-casing pass would preserve this.
    const reason = "a government ID is required for accounts receiving over USD 5,000 (ref 7b/2)";
    const desk = payoutDesk(standing("restricted", { disabled_reason: reason }));
    expect(desk.detail).toBe(reason);
    expect(desk.canReceive).toBe(false);
    expect(desk.action?.kind).toBe("fix");
  });

  it("still says something useful when the rail refuses and explains nothing", () => {
    const desk = payoutDesk(standing("restricted", { disabled_reason: null }));
    expect(desk.detail).not.toBe("");
    expect(desk.detail).toContain("nothing is lost");
    // It must not invent a reason it does not have.
    expect(desk.action?.kind).toBe("fix");
  });

  it("surfaces the rail's outstanding requirements without rewording them", () => {
    const due = ["individual.verification.document", "external_account"];
    const desk = payoutDesk(standing("restricted", { requirements_due: due }));
    expect(desk.outstanding).toEqual(due);
  });

  it("drops blank requirement entries rather than rendering an empty bullet", () => {
    const desk = payoutDesk(
      standing("restricted", { requirements_due: ["external_account", "", "   "] }),
    );
    expect(desk.outstanding).toEqual(["external_account"]);
  });

  // The split inside `onboarding`. Somebody who submitted everything is WAITING; telling them to
  // "finish" sends them back through a form they have already completed.
  it("distinguishes an unfinished setup from one the rail is still checking", () => {
    const unfinished = payoutDesk(standing("onboarding", { details_submitted: false }));
    expect(unfinished.action?.label).toContain("Finish");
    expect(unfinished.detail).toContain("did not finish");

    const waiting = payoutDesk(standing("onboarding", { details_submitted: true }));
    expect(waiting.action?.label).not.toContain("Finish");
    expect(waiting.detail).toContain("Nothing is needed from you right now");
    expect(waiting.canReceive).toBe(false);
  });

  it("says a deployment has no rail rather than showing a broken door", () => {
    const desk = payoutDesk(null);
    expect(desk.action).toBeNull();
    expect(desk.canReceive).toBe(false);
    expect(desk.headline).toContain("no payout rail");
  });

  it("says the same for the API's own no-rail answer", () => {
    expect(payoutDesk("no-rail")).toEqual(payoutDesk(null));
  });

  // A signed-in buyer with no handle reads 409 from the API. Told "this deployment has no payout
  // rail", they went looking for a fault that was not there; the step that is theirs is a handle.
  it("tells an account without a handle to claim one, not that the rail is missing", () => {
    const desk = payoutDesk("no-handle");
    expect(desk.headline).toContain("handle");
    expect(desk.headline).not.toContain("no payout rail");
    expect(desk.detail).not.toContain("no rail");
    // The form that claims one, and not the page that explains selling.
    expect(desk.link).toEqual({ href: "/dashboard?view=claim", label: "Claim a handle" });
    // A workspace's owner needs no handle: their payouts are set up somewhere else.
    expect(desk.also?.href).toBe("/dashboard/workspace");
    expect(desk.action).toBeNull();
    expect(desk.canReceive).toBe(false);
  });

  it("sends a reader with no session to sign in", () => {
    const desk = payoutDesk("signed-out");
    expect(desk.link?.href).toBe("/login");
    expect(desk.headline).not.toContain("no payout rail");
    expect(desk.canReceive).toBe(false);
  });

  // Every state must answer the one question the page exists to answer. A state that fell through
  // to an empty string would render a blank panel over somebody's money.
  it("answers in a sentence in every state the rail can report", () => {
    for (const state of ["none", "onboarding", "restricted", "enabled"] as const) {
      const desk = payoutDesk(standing(state));
      expect(desk.headline.trim().length, `${state} headline`).toBeGreaterThan(0);
      expect(desk.detail.trim().length, `${state} detail`).toBeGreaterThan(0);
    }
  });

  // Only one state may ever claim the money can move. This is the assertion that would fail if a
  // future edit made an in-progress state look finished.
  it("reports that money can reach the seller in exactly one state", () => {
    const receiving = (["none", "onboarding", "restricted", "enabled"] as const).filter(
      (state) => payoutDesk(standing(state)).canReceive,
    );
    expect(receiving).toEqual(["enabled"]);
  });
});

describe("when the money is expected", () => {
  it("says a duration rather than a number the reader has to interpret", () => {
    expect(guardClause(24)).toBe("a day after the sale settles");
    expect(guardClause(48)).toBe("2 days after the sale settles");
    expect(guardClause(1)).toBe("1 hour after the sale settles");
    expect(guardClause(12)).toBe("12 hours after the sale settles");
  });

  it("does not print a delay it does not have", () => {
    expect(guardClause(0)).toBe("as soon as the sale settles");
    // A missing or malformed value must not reach the page as "NaN hours after the sale settles".
    expect(guardClause(Number.NaN)).toBe("as soon as the sale settles");
    expect(guardClause(-1)).toBe("as soon as the sale settles");
  });
});

describe("a seller earning with nowhere to be paid", () => {
  it("is the case worth raising, and only when they have actually earned", () => {
    expect(earningWithNowhereToGo(standing("none"), 6_000)).toBe(true);
    expect(earningWithNowhereToGo(standing("restricted"), 6_000)).toBe(true);
    // Set up: the money has somewhere to go, so there is nothing to raise.
    expect(earningWithNowhereToGo(standing("enabled"), 6_000)).toBe(false);
    // Not yet earning: a checklist item, not an urgent one.
    expect(earningWithNowhereToGo(standing("none"), 0)).toBe(false);
  });

  it("counts a stopped enabled account as nowhere to be paid", () => {
    // The disagreement case again, from the other side: `state: enabled` is not enough.
    expect(earningWithNowhereToGo(standing("enabled", { payouts_enabled: false }), 6_000)).toBe(
      true,
    );
  });
});

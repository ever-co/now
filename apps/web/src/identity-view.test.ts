// SPDX-License-Identifier: Apache-2.0
/**
 * Identity verification copy and badge (`src/identity/view.ts`) — spec 026 US5, FR-023, FR-024.
 *
 * Three groups, and the reason each is a unit test rather than an e2e is the same as for the
 * market view: the sentences are a pure function of the API's answer, and the API's identity
 * route does not exist yet. The e2e (`e2e/identity.spec.ts`) proves the panel's ABSENCE with the
 * flag off; this file is the control that says what the panel would be — every state, every
 * sentence, every control — so that absence is the absence of something real.
 *
 *  1. **Every state has its sentence and its control** (the US5 table, row by row), and no
 *     state is missing: the test iterates `IDENTITY_STATES`, so a state added to the union and
 *     not to the table fails here before it fails a seller.
 *  2. **The price is one number, one formatter** (FR-007): the label on the opt-in control and the
 *     price in the unverified copy are both `moneyMinor` of the same minor units, byte-equal, for
 *     three distinct prices — none of them a real price, because none is set.
 *  3. **The badge is positive-only** (FR-023) with its ruled text and meaning (FR-024): verified
 *     renders the pill with the exact words, unverified renders NOTHING — asserted against the
 *     verified control in the same test, so an empty-string renderer for both would fail.
 */
import { describe, expect, it } from "vitest";

import {
  dayOf,
  ID_VERIFIED_MEANING,
  ID_VERIFIED_TEXT,
  IDENTITY_STATES,
  monthYear,
  optInLabel,
  panelCopy,
  renderIdVerifiedPill,
} from "./identity/view";
import { moneyMinor } from "./market/view";
import type { IdentityOffer, IdentityState } from "./server/my";

/**
 * A fixture price. NOT a real price: spec 026's MUST-CONFIRM keeps every real number out of this
 * repository until Stripe's own pricing page has been read. 1234 minor units is chosen precisely
 * because it is not a number anyone would mistake for the fee.
 */
const PRICE_MINOR = 1234;

function offer(state: IdentityState, extra: Partial<IdentityOffer> = {}): IdentityOffer {
  return {
    offered: true,
    state,
    price_minor: PRICE_MINOR,
    currency: "USD",
    ...extra,
  };
}

describe("panelCopy — every state in the US5 table", () => {
  it("covers every state in IDENTITY_STATES with at least one sentence", () => {
    for (const state of IDENTITY_STATES) {
      const copy = panelCopy(offer(state));
      expect(copy.lines.length, state).toBeGreaterThan(0);
      for (const line of copy.lines) expect(line.trim().length, state).toBeGreaterThan(10);
    }
    // The control that the loop above meant something: the union and the list agree in size.
    expect(IDENTITY_STATES).toHaveLength(10);
  });

  it("unverified: optional, what Stripe asks for, the price, non-refundable, what it buys, what it does not say — in that order", () => {
    const copy = panelCopy(offer("unverified"));
    expect(copy.lines).toHaveLength(5);
    expect(copy.lines[0]).toContain("optional");
    expect(copy.lines[1]).toContain("government ID");
    expect(copy.lines[1]).toContain("selfie");
    expect(copy.lines[1]).toContain("Stripe's own page");
    expect(copy.lines[2]).toContain(moneyMinor(PRICE_MINOR, "USD"));
    expect(copy.lines[2]).toContain("not refunded");
    expect(copy.lines[3]).toContain("ID verified");
    expect(copy.lines[3]).toContain("24 hours");
    expect(copy.lines[4]).toBe("It says who you are, not how good the work is.");
    expect(copy.control).toEqual({ kind: "opt_in", label: optInLabel(offer("unverified")) });
  });

  it("pending_payment: says nothing is charged if the seller walks away, and resumes only when there is a checkout to resume", () => {
    const without = panelCopy(offer("pending_payment"));
    expect(without.lines[0]).toContain("have not paid");
    expect(without.lines[0]).toContain("nothing is charged");
    expect(without.control).toBeNull();
    // The control: with a URL the same state offers the resume link.
    const withUrl = panelCopy(offer("pending_payment", { checkout_url: "/pay/ck_1?t=abc" }));
    expect(withUrl.control).toEqual({
      kind: "link",
      label: "Resume checkout",
      href: "/pay/ck_1?t=abc",
    });
  });

  it("awaiting_check: 'starting' before Stripe answered, 'continue' once the hosted URL exists", () => {
    const starting = panelCopy(offer("awaiting_check"));
    expect(starting.lines[0]).toBe("Paid. We are starting your check with Stripe.");
    expect(starting.control).toBeNull();
    const ready = panelCopy(offer("awaiting_check", { hosted_url: "https://verify.stripe.com/x" }));
    expect(ready.lines[0]).toBe("Paid. Continue on Stripe's page to submit your ID.");
    expect(ready.control).toEqual({
      kind: "link",
      label: "Continue to Stripe",
      href: "https://verify.stripe.com/x",
    });
  });

  it("processing: says so, and offers nothing to press", () => {
    const copy = panelCopy(offer("processing"));
    expect(copy.lines[0]).toContain("Stripe is checking your documents");
    expect(copy.control).toBeNull();
  });

  it("requires_input: prints the API's plain-words category and a retry link, never a Stripe reason", () => {
    const copy = panelCopy(
      offer("requires_input", {
        error_category: "The document could not be read. Try again with better light.",
        hosted_url: "https://verify.stripe.com/x",
      }),
    );
    expect(copy.lines).toEqual(["The document could not be read. Try again with better light."]);
    expect(copy.control).toEqual({
      kind: "link",
      label: "Try again on Stripe",
      href: "https://verify.stripe.com/x",
    });
    // Without a category the seller still gets a sentence, not a blank.
    const bare = panelCopy(offer("requires_input"));
    expect(bare.lines[0]).toContain("Stripe needs something more");
    expect(bare.control).toBeNull();
  });

  it("verified: the month it was verified, the badge, the guard — and nothing to press", () => {
    const copy = panelCopy(offer("verified", { verified_since: "2026-09" }));
    expect(copy.lines).toEqual([
      "ID verified since September 2026. The badge is on your page; your guard is at most 24 hours.",
    ]);
    expect(copy.control).toBeNull();
    expect(panelCopy(offer("verified")).lines[0]).toMatch(/^ID verified\. The badge/);
  });

  it("canceled: the charge is not returned, a new check needs a new opt-in — and offers it", () => {
    const copy = panelCopy(offer("canceled"));
    expect(copy.lines[0]).toContain("not returned");
    expect(copy.lines[0]).toContain("new opt-in");
    expect(copy.control?.kind).toBe("opt_in");
  });

  it("failed_to_start: the one refund shape (FR-031), said plainly, with nothing to press", () => {
    const copy = panelCopy(offer("failed_to_start"));
    expect(copy.lines[0]).toContain("returned in full");
    expect(copy.control).toBeNull();
  });

  it("revoked and lapsed: the day it happened, and a fresh paid opt-in", () => {
    // Both states now say what was LOST as well as when. "Your verification was withdrawn." on
    // its own tells a seller that something happened to them and not what changed — and what
    // changed (the badge, and the payout guard going back to 48–72 hours) is the half that
    // decides whether they pay for another check.
    const consequence =
      "The badge is off your page and your guard is back to 48–72 hours. Verifying again is a " +
      "new check at the same price.";
    const revoked = panelCopy(offer("revoked", { last_updated: "2026-09-05T01:02:03Z" }));
    expect(revoked.lines).toEqual([
      "Your verification was withdrawn on 5 September 2026.",
      consequence,
    ]);
    expect(revoked.control?.kind).toBe("opt_in");
    const lapsed = panelCopy(offer("lapsed", { last_updated: "2026-12-31T23:59:59Z" }));
    expect(lapsed.lines).toEqual(["Your verification lapsed on 31 December 2026.", consequence]);
    expect(lapsed.control?.kind).toBe("opt_in");
    // No timestamp: still a sentence, still the control.
    expect(panelCopy(offer("revoked")).lines[0]).toBe("Your verification was withdrawn.");
  });
});

describe("the price is one number rendered by one formatter (FR-007)", () => {
  it.each([[1234], [99], [250_000]])("for %d minor units", (minor) => {
    const o = offer("unverified", { price_minor: minor });
    const rendered = moneyMinor(minor, "USD");
    expect(optInLabel(o)).toBe(`Verify my ID for ${rendered}`);
    const copy = panelCopy(o);
    expect(copy.control).toEqual({ kind: "opt_in", label: `Verify my ID for ${rendered}` });
    expect(copy.lines[2]).toContain(rendered);
  });

  it("formats a non-USD price the way the checkout does — explicit code, never a wrong symbol", () => {
    expect(optInLabel({ price_minor: 1234, currency: "EUR" })).toBe("Verify my ID for 12.34 EUR");
  });
});

describe("dates", () => {
  it("renders YYYY-MM as a month and year, and returns anything else untouched", () => {
    expect(monthYear("2026-01")).toBe("January 2026");
    expect(monthYear("2026-12")).toBe("December 2026");
    expect(monthYear("2026-13")).toBe("2026-13");
    expect(monthYear("soon")).toBe("soon");
  });

  it("renders the UTC day of an ISO timestamp, and returns anything else untouched", () => {
    expect(dayOf("2026-09-05T23:59:59Z")).toBe("5 September 2026");
    expect(dayOf("2026-09-05")).toBe("5 September 2026");
    expect(dayOf("yesterday")).toBe("yesterday");
  });
});

describe("renderIdVerifiedPill — positive-only (FR-023), ruled words (FR-024)", () => {
  it("renders the pill for a verified seller with the exact text and the one meaning as its title", () => {
    const html = renderIdVerifiedPill(true);
    expect(html).toContain("data-id-verified");
    expect(html).toContain(`>${ID_VERIFIED_TEXT}</span>`);
    expect(html).toContain(`title="${ID_VERIFIED_MEANING}"`);
    expect(ID_VERIFIED_TEXT).toBe("ID verified");
    expect(ID_VERIFIED_MEANING).toBe(
      "Ever Now has checked a government ID and a matching selfie through Stripe Identity. It says who this seller is, not how good the work is.",
    );
  });

  it("renders NOTHING for an unverified seller — no word, no class, no attribute", () => {
    // The control first: the same function, the other way, produces the mark.
    expect(renderIdVerifiedPill(true)).not.toBe("");
    expect(renderIdVerifiedPill(false)).toBe("");
  });

  it("escapes the meaning sentence in the attribute position", () => {
    // The sentence is a constant today; the escape is what keeps it safe the day someone adds a
    // quotation mark to it.
    const html = renderIdVerifiedPill(true);
    expect(html).not.toMatch(/title="[^"]*"[^"]*"[^>]*>/);
  });
});

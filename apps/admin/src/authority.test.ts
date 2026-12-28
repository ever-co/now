// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import {
  isScope,
  may,
  minutesLeft,
  navFor,
  refusalFor,
  SCOPE_PURPOSE,
  SCOPES,
  type StaffSession,
} from "./authority";

/**
 * The precedence in `refusalFor` is the whole point of the file, so it is asserted case by case
 * rather than through one happy path. A control that is disabled for the wrong reason sends
 * somebody to fix the wrong thing, which is worse than a control that just says "no".
 */

function session(overrides: Partial<StaffSession> = {}): StaffSession {
  return {
    account: { id: "01ACCOUNT", email: "staff@example.test" },
    scopes: ["moderation.review"],
    factor: {
      enrolled: true,
      presented_on_this_session: true,
      recovery_codes_remaining: 10,
      locked: false,
    },
    session: {
      created_at: "2026-09-03T08:00:00Z",
      expires_at: "2026-09-03T20:00:00Z",
      audience: "admin",
    },
    effective: true,
    ...overrides,
  };
}

describe("refusalFor", () => {
  it("admits a holder whose factor is enrolled and presented", () => {
    expect(refusalFor(session(), "moderation.review")).toBeNull();
    expect(may(session(), "moderation.review")).toBe(true);
  });

  it("names the missing capability when everything else is in order", () => {
    expect(refusalFor(session(), "ledger.read")).toBe("You do not hold ledger.read.");
  });

  it("asks for enrolment BEFORE presentation, because an unenrolled person has no code to type", () => {
    const unenrolled = session({
      factor: {
        enrolled: false,
        presented_on_this_session: false,
        recovery_codes_remaining: 0,
        locked: false,
      },
    });
    expect(refusalFor(unenrolled, "moderation.review")).toBe(
      "Every capability is inert until you enrol a second factor.",
    );
  });

  it("reports enrolment even for a scope that is NOT held — the grant is not the blocker", () => {
    // The order matters here specifically: told "you do not hold ledger.read", somebody goes and
    // asks for a grant. Told the truth, they enrol and find they hold it already.
    const unenrolled = session({
      scopes: [],
      factor: {
        enrolled: false,
        presented_on_this_session: false,
        recovery_codes_remaining: 0,
        locked: false,
      },
    });
    expect(refusalFor(unenrolled, "ledger.read")).toBe(
      "Every capability is inert until you enrol a second factor.",
    );
  });

  it("asks for the code when the factor exists but this session has not presented it", () => {
    const notPresented = session({
      factor: {
        enrolled: true,
        presented_on_this_session: false,
        recovery_codes_remaining: 10,
        locked: false,
      },
    });
    expect(refusalFor(notPresented, "moderation.review")).toBe(
      "Present your second factor for this session before acting.",
    );
  });

  it("asks an anonymous visitor to sign in, and never throws on a null session", () => {
    expect(refusalFor(null, "scope.grant")).toBe(
      "Sign in to act — this desk is behind a staff session.",
    );
    expect(may(null, "scope.grant")).toBe(false);
  });

  it("returns exactly one sentence, never a list", () => {
    // The desk's contract is ONE reason. A control that showed three would be back to making the
    // reader diagnose their own session.
    const broken = session({
      scopes: [],
      factor: {
        enrolled: false,
        presented_on_this_session: false,
        recovery_codes_remaining: 0,
        locked: true,
      },
    });
    const reason = refusalFor(broken, "ledger.read");
    expect(reason).not.toBeNull();
    expect(reason?.split(".").filter((part) => part.trim().length > 0)).toHaveLength(1);
  });
});

describe("the vocabulary", () => {
  it("is the eleven capabilities the API knows, and nothing else", () => {
    // Byte-identical to `ever_now_auth::Scope::ALL`. A tenth entry here that the API refuses would
    // render a grant control that can only ever answer 422.
    expect([...SCOPES]).toEqual([
      "moderation.review",
      "refund.issue",
      "ledger.read",
      "account.suspend",
      "appeal.rule",
      "evidence.review",
      "payout.promote",
      "handle.release",
      "seller.kind",
      "payee.register",
      "scope.grant",
    ]);
  });

  it("explains every capability it lists", () => {
    for (const scope of SCOPES) {
      expect(SCOPE_PURPOSE[scope], scope).toBeTruthy();
    }
  });

  it("refuses a name that is not in the vocabulary", () => {
    expect(isScope("moderation.review")).toBe(true);
    expect(isScope("moderation.approve")).toBe(false);
    expect(isScope("")).toBe(false);
  });
});

describe("navFor", () => {
  it("shows only what the session's grants admit, plus the two that need none", () => {
    const nav = navFor(session({ scopes: ["appeal.rule"] })).map((item) => item.href);
    expect(nav).toEqual(["/", "/appeals", "/2fa"]);
  });

  it("keeps the capability's link visible when the factor is not yet enrolled", () => {
    // Otherwise the desk goes blank at exactly the moment its only job is to explain why nothing
    // works, and the page that would explain it is the one that vanished.
    const nav = navFor(
      session({
        scopes: ["ledger.read"],
        factor: {
          enrolled: false,
          presented_on_this_session: false,
          recovery_codes_remaining: 0,
          locked: false,
        },
      }),
    ).map((item) => item.href);
    expect(nav).toContain("/ledger");
    expect(nav).toContain("/2fa");
  });

  it("shows nothing at all to an anonymous visitor", () => {
    expect(navFor(null)).toEqual([]);
  });
});

describe("minutesLeft", () => {
  it("counts down to the absolute expiry", () => {
    expect(minutesLeft(session(), new Date("2026-09-03T19:30:00Z"))).toBe(30);
  });

  it("is null once the session has expired, rather than a negative number", () => {
    expect(minutesLeft(session(), new Date("2026-09-03T20:00:01Z"))).toBeNull();
  });

  it("is null for an unreadable timestamp rather than NaN in the markup", () => {
    const broken = session({
      session: { created_at: "", expires_at: "not a date", audience: "admin" },
    });
    expect(minutesLeft(broken, new Date())).toBeNull();
  });
});

// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import {
  codesLeft,
  filterAccounts,
  isTakeover,
  type PayeeRow,
  parseWindows,
  pausedAccounts,
  payeeState,
  receiving,
  releaseWords,
  resumable,
  setupKey,
  setupSteps,
  unrouted,
  type WorkspaceAccount,
  type WorkspaceOverview,
  windowsText,
} from "./workspace";

describe("releaseWords", () => {
  // Spec 033: a declined capture's sale is `void`, which the table must not print raw.
  it("names a void sale as not paid and leaves the others as stored", () => {
    expect(releaseWords("void")).toBe("Not paid");
    expect(releaseWords("released")).toBe("released");
  });
});

const account = (over: Partial<WorkspaceAccount>): WorkspaceAccount => ({
  id: "01A",
  handle: "agent-a",
  kind: "agent",
  paused: false,
  deactivated: false,
  suspended: false,
  payee: null,
  listing_version: "v1",
  ...over,
});

describe("filterAccounts", () => {
  const accounts = [
    account({ id: "1", kind: "agent", payee: "payee_a" }),
    account({ id: "2", kind: "human", paused: true, payee: null }),
    account({ id: "3", kind: "agent", paused: true, payee: "payee_b" }),
  ];

  it("matches the displayed status and searches handles case-insensitively", () => {
    const rows = [
      ...accounts,
      account({ id: "4", deactivated: true }),
      account({ id: "5", suspended: true }),
      account({ id: "6", handle: null }),
      account({ id: "7", listing_version: null }),
    ];
    expect(filterAccounts(rows, { paused: "no", handle: "AGENT-A" }).map((row) => row.id)).toEqual([
      "1",
    ]);
    expect(filterAccounts(rows, { paused: "suspended" }).map((row) => row.id)).toEqual(["5"]);
    expect(filterAccounts(rows, { paused: "unlisted" }).map((row) => row.id)).toEqual(["6", "7"]);
    expect(filterAccounts(rows, { handle: "other" })).toEqual([]);
  });

  it("keeps everything with no filter (the control)", () => {
    expect(filterAccounts(accounts, {}).map((a) => a.id)).toEqual(["1", "2", "3"]);
  });

  it("narrows by kind, paused and payee, together", () => {
    expect(filterAccounts(accounts, { kind: "agent" }).map((a) => a.id)).toEqual(["1", "3"]);
    expect(filterAccounts(accounts, { paused: "yes" }).map((a) => a.id)).toEqual(["2", "3"]);
    expect(filterAccounts(accounts, { paused: "no" }).map((a) => a.id)).toEqual(["1"]);
    expect(filterAccounts(accounts, { payee: "payee_b" }).map((a) => a.id)).toEqual(["3"]);
    expect(filterAccounts(accounts, { kind: "agent", paused: "yes" }).map((a) => a.id)).toEqual([
      "3",
    ]);
  });

  it("finds the unrouted accounts — the ones whose sales would wait for a payee", () => {
    expect(filterAccounts(accounts, { payee: "none" }).map((a) => a.id)).toEqual(["2"]);
  });
});

describe("parseWindows", () => {
  it("reads one window per line, skipping blanks and comments, and adds missing seconds", () => {
    const parsed = parseWindows(
      "# Monday\n2026-11-02T09:00Z, 2026-11-02T12:00Z, 2\n\n2026-11-03T09:00:00Z,2026-11-03T10:00:00Z,1\n",
    );
    expect(parsed).toEqual({
      ok: true,
      windows: [
        { start: "2026-11-02T09:00:00Z", end: "2026-11-02T12:00:00Z", capacity: 2 },
        { start: "2026-11-03T09:00:00Z", end: "2026-11-03T10:00:00Z", capacity: 1 },
      ],
    });
  });

  it("names the line it cannot read", () => {
    const parsed = parseWindows("2026-11-02T09:00Z, 2026-11-02T12:00Z, 2\nnext monday, 3");
    expect(parsed.ok).toBe(false);
    expect(parsed.ok ? "" : parsed.error).toContain("line 2");
  });

  it("round-trips what the editor shows", () => {
    const text = windowsText([
      {
        start: "2026-11-02T09:00:00Z",
        end: "2026-11-02T12:00:00Z",
        capacity: 2,
        booked: 1,
        held: 0,
        free: 1,
      },
    ]);
    expect(parseWindows(text)).toEqual({
      ok: true,
      windows: [{ start: "2026-11-02T09:00:00Z", end: "2026-11-02T12:00:00Z", capacity: 2 }],
    });
  });
});

describe("payeeState", () => {
  const kyc = {
    can_receive: false,
    onboarding_complete: false,
    blocked_reason: null,
    requirements_due: [],
  };
  it("says where a payee stands, most decisive fact first", () => {
    expect(payeeState({ kyc: { ...kyc, can_receive: true } })).toBe("Receiving payouts");
    expect(payeeState({ kyc: { ...kyc, blocked_reason: "requirements.past_due" } })).toBe(
      "Blocked: requirements.past_due",
    );
    expect(payeeState({ kyc })).toBe("Onboarding not finished");
    expect(payeeState({ kyc: { ...kyc, onboarding_complete: true } })).toBe(
      "Waiting for the payment rail",
    );
  });
});

// ── Taking a workspace over (spec 047) ────────────────────────────────────────────────

describe("isTakeover", () => {
  it("is the owner's pending workspace, and never an invitation to somebody else's", () => {
    expect(isTakeover({ role: "owner" })).toBe(true);
    expect(isTakeover({ role: "admin" })).toBe(false);
    expect(isTakeover({ role: "member" })).toBe(false);
    expect(isTakeover({})).toBe(false);
  });
});

const overview = (
  role: string,
  over: {
    terms?: boolean;
    factor?: { available: boolean; enrolled: boolean };
  } = {},
): WorkspaceOverview => ({
  workspace: {
    id: "ws-1",
    name: "Northwind Studio",
    platform_entity: "ever-technologies-ltd",
    suspended: false,
    ...(over.terms === undefined ? {} : { seller_terms_accepted: over.terms }),
  },
  accounts: 3,
  limits: { accounts: 1000 },
  payees: [],
  caller: {
    kind: "session",
    role,
    second_factor: over.factor ?? { available: true, enrolled: false },
  },
});

const payee = (canReceive: boolean): PayeeRow => ({
  id: "payee_1",
  kind: "own",
  label: "Northwind Studio",
  kyc: {
    can_receive: canReceive,
    onboarding_complete: canReceive,
    blocked_reason: null,
    requirements_due: [],
  },
  accounts_routed: 0,
  held_by_owner: true,
});

describe("unrouted and pausedAccounts", () => {
  const accounts = [
    account({ id: "1", payee: null, paused: true }),
    account({ id: "2", payee: "payee_1", paused: false }),
    account({ id: "3", payee: null, paused: true, deactivated: true }),
    account({ id: "4", payee: null, paused: true, handle: null }),
  ];

  it("count the accounts that sell under a handle and are not deactivated", () => {
    expect(unrouted(accounts).map((row) => row.id)).toEqual(["1"]);
    expect(pausedAccounts(accounts).map((row) => row.id)).toEqual(["1"]);
  });

  it("are empty once every account is routed and on sale (the control)", () => {
    const done = [account({ id: "1", payee: "payee_1" }), account({ id: "2", payee: "payee_1" })];
    expect(unrouted(done)).toEqual([]);
    expect(pausedAccounts(done)).toEqual([]);
  });
});

describe("resumable", () => {
  // What the page says a resume can put on sale: the accounts with somewhere to be paid NOW.
  // The API holds the rule itself.
  const ready = { ...payee(true), id: "payee_ready" };
  const pending = { ...payee(false), id: "payee_pending" };
  const accounts = [
    account({ id: "1", payee: null, paused: true }),
    account({ id: "2", payee: "payee_ready", paused: true }),
    account({ id: "3", payee: "payee_ready", paused: false }),
    account({ id: "4", payee: "payee_ready", paused: true, deactivated: true }),
    account({ id: "5", payee: "payee_ready", paused: true, handle: null }),
    account({ id: "6", payee: "payee_pending", paused: true }),
    account({ id: "7", payee: "payee_gone", paused: true }),
  ];

  it("is the paused accounts routed to a payee that can receive, and no others", () => {
    expect(pausedAccounts(accounts).map((row) => row.id)).toEqual(["1", "2", "6", "7"]);
    // Not the unrouted one, not the one whose payee is still onboarding, and not one routed to
    // a payee this workspace no longer lists.
    expect(resumable(accounts, [ready, pending]).map((row) => row.id)).toEqual(["2"]);
  });

  it("is empty while no payee can receive, and every routed one once its payee can", () => {
    expect(resumable(accounts, [pending])).toEqual([]);
    expect(resumable(accounts, [])).toEqual([]);
    const both = [ready, { ...pending, kyc: ready.kyc }];
    expect(resumable(accounts, both).map((row) => row.id)).toEqual(["2", "6"]);
  });
});

describe("receiving", () => {
  it("is the payees that can be paid now, which is all that 'Route all' offers", () => {
    const ready = { ...payee(true), id: "payee_ready" };
    const pending = { ...payee(false), id: "payee_pending" };
    expect(receiving([pending, ready]).map((row) => row.id)).toEqual(["payee_ready"]);
    expect(receiving([pending])).toEqual([]);
  });
});

describe("setupSteps", () => {
  const fresh = [
    account({ id: "1", payee: null, paused: true }),
    account({ id: "2", payee: null, paused: true }),
  ];
  const state = (steps: ReturnType<typeof setupSteps>) =>
    Object.fromEntries(steps.map((step) => [step.key, step.done]));

  it("lists, for an owner who has just taken over, what is left in the order it is done", () => {
    const steps = setupSteps(overview("owner", { terms: true }), [], fresh);
    expect(steps.map((step) => step.key)).toEqual(["terms", "payee", "route", "resume"]);
    expect(state(steps)).toEqual({
      terms: true,
      payee: false,
      route: false,
      resume: false,
    });
    expect(steps[2]?.detail).toBe(
      "2 accounts have no payee. Assign a payee before resuming sales. Any existing proceeds stay owed.",
    );
    expect(steps[3]?.detail).toBe(
      "2 accounts are listed and paused. Buyers can see the price but cannot buy yet.",
    );
    // Each unfinished step says where on the page it is done.
    expect(steps.filter((step) => !step.done).every((step) => step.href?.startsWith("#"))).toBe(
      true,
    );
  });

  it("marks each step done by its own fact, one at a time", () => {
    const enrolled = { available: true, enrolled: true };
    expect(setupSteps(overview("owner", { terms: true, factor: enrolled }), [], fresh)).toEqual(
      setupSteps(overview("owner", { terms: true }), [], fresh),
    );
    // A payee that cannot receive yet is attached, and not done.
    const waiting = setupSteps(overview("owner"), [payee(false)], fresh);
    expect(state(waiting).payee).toBe(false);
    expect(waiting[1]?.detail).toContain("cannot receive payouts yet");
    expect(state(setupSteps(overview("owner"), [payee(true)], fresh)).payee).toBe(true);
    const routed = fresh.map((row) => ({ ...row, payee: "payee_1" }));
    expect(state(setupSteps(overview("owner"), [payee(true)], routed)).route).toBe(true);
    const selling = routed.map((row) => ({ ...row, paused: false }));
    const all = setupSteps(
      overview("owner", { terms: true, factor: enrolled }),
      [payee(true)],
      selling,
    );
    expect(all.every((step) => step.done)).toBe(true);
  });

  it("never calls the accounts done when they could not be read", () => {
    // `null` is "the list did not arrive", which is not "there is nothing left to do".
    const unread = setupSteps(
      overview("owner", { terms: true, factor: { available: true, enrolled: true } }),
      [payee(true)],
      null,
    );
    expect(state(unread)).toEqual({
      terms: true,
      payee: true,
      route: false,
      resume: false,
    });
    for (const step of [unread[2], unread[3]]) {
      expect(step?.detail).toBe(
        "The accounts could not be read just now, so this is not known. Reload the page.",
      );
    }
    // The control: the same owner with an empty workspace really has nothing left.
    const empty = setupSteps(
      overview("owner", { terms: true, factor: { available: true, enrolled: true } }),
      [payee(true)],
      [],
    );
    expect(empty.every((step) => step.done)).toBe(true);
  });

  it("counts one account in the singular", () => {
    const one = setupSteps(overview("owner"), [], [account({ payee: null, paused: true })]);
    expect(one[2]?.detail).toContain("1 account has no payee");
    expect(one[3]?.detail).toContain("1 account is listed and paused");
  });

  it("never makes an unavailable factor a setup prerequisite", () => {
    const steps = setupSteps(
      overview("owner", { factor: { available: false, enrolled: false } }),
      [],
      fresh,
    );
    expect(steps[1]?.done).toBe(false);
    expect(steps.map((step) => step.key)).toEqual(["terms", "payee", "route", "resume"]);
  });

  it("treats a workspace opened by its owner as having accepted, and a set-up one as not", () => {
    expect(state(setupSteps(overview("owner"), [], fresh)).terms).toBe(true);
    expect(state(setupSteps(overview("owner", { terms: false }), [], fresh)).terms).toBe(false);
  });

  it("is nobody's to-do but the owner's", () => {
    expect(setupSteps(overview("admin"), [], fresh)).toEqual([]);
    expect(setupSteps(overview("member"), [], fresh)).toEqual([]);
    expect(setupSteps(null, [], fresh)).toEqual([]);
  });
});

describe("codesLeft", () => {
  it("counts recovery codes as a person reads them", () => {
    expect(codesLeft(10)).toBe("10 recovery codes");
    expect(codesLeft(1)).toBe("1 recovery code");
    expect(codesLeft(0)).toBe("0 recovery codes");
  });
});

describe("setupKey", () => {
  it("is the secret a person types into an authenticator", () => {
    expect(
      setupKey("otpauth://totp/Ever%20Now:owner?secret=JBSWY3DPEHPK3PXP&issuer=Ever%20Now"),
    ).toBe("JBSWY3DPEHPK3PXP");
  });

  it("is null for a URI that carries none, so the page prints the URI instead", () => {
    expect(setupKey("otpauth://totp/Ever%20Now:owner?issuer=Ever%20Now")).toBeNull();
    expect(setupKey("otpauth://totp/x?secret=not%20base32!")).toBeNull();
    expect(setupKey("")).toBeNull();
  });
});

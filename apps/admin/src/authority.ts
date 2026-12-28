// SPDX-License-Identifier: Apache-2.0
/**
 * What this session may do, and — when it may not — **the one reason why**.
 *
 * # Why this is a pure function with its own test
 *
 * Every control on this desk is either live or disabled-with-a-reason, and there are dozens of
 * them across eleven pages. Deciding that inline, per control, is how a desk ends up telling one
 * person "you do not hold ledger.read" on one page and "sign in again" on the next, for the same
 * session, in the same second. So the decision is made once, here, by a function that takes the
 * session state and a capability and returns either `null` (act) or exactly one sentence.
 *
 * # It mirrors the API's order, deliberately, and says so
 *
 * `crates/api/src/staff.rs::scope_refusal` checks, in this order: admin audience, then the grant,
 * then whether a factor is ENROLLED, then whether it was PRESENTED on this session, then the
 * session's age. This function reproduces that order (minus the audience check, which cannot fail
 * here — this origin only ever mints admin sessions).
 *
 * The order is not cosmetic. Told "present your second factor" when the real problem is that no
 * factor is enrolled, a person opens their authenticator and finds nothing there. Told "you do not
 * hold that capability" when the real problem is that nothing is enrolled, they go and ask for a
 * grant they already have. **Enrolment before presentation, and both before the scope**, is what
 * makes the sentence actionable.
 *
 * 🛑 If `scope_refusal` ever changes order, this must change with it. The desk disagreeing with the
 * gate is worse than the desk saying nothing: a disabled button whose reason is wrong sends
 * somebody to fix the wrong thing.
 */

/** The closed vocabulary — `ever_now_auth::Scope`, verbatim (D26 §3, D82, D88). */
export const SCOPES = [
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
] as const;

/** One capability. Unknown strings are not scopes — the vocabulary is closed on both sides. */
export type Scope = (typeof SCOPES)[number];

/** What each capability is FOR, in the words the grant page shows beside it. */
export const SCOPE_PURPOSE: Record<Scope, string> = {
  "moderation.review": "Read the held-content queue and decide what publishes.",
  "refund.issue":
    "Issue a refund outside the automatic policy path. No route uses this yet — the money lane owns every refund.",
  "ledger.read": "Read the money record: entries, postings, references.",
  "account.suspend": "Suspend an account, and lift it. Stops claims, bids and listing changes.",
  "appeal.rule": "Rule on an escrow refusal appeal. Records an outcome; moves no money.",
  "evidence.review": "See the seller's submitted evidence on an appeal.",
  "payout.promote": "Move a seller's payout tier by hand.",
  "handle.release": "Release a retired handle back into the namespace.",
  "seller.kind":
    "Correct what a seller IS — human or agent. Write-once for the seller, because it decides their board, their badge and their block ladder; this is the only way it moves.",
  "payee.register":
    "Register a receiving position as a seller-of-record payee that workspace owners may attach. Decides where other sellers' earnings may be sent.",
  "scope.grant": "Grant and revoke capabilities. Implied by no other capability.",
};

/** Whether a string names a capability. */
export function isScope(value: string): value is Scope {
  return (SCOPES as readonly string[]).includes(value);
}

/** The session state the desk reads, as `GET /v1/staff/me` returns it. */
export type StaffSession = {
  account: { id: string; email: string };
  /** Live grants. Never empty — an empty set is not staff, and the API refuses it. */
  scopes: string[];
  factor: {
    enrolled: boolean;
    presented_on_this_session: boolean;
    recovery_codes_remaining: number;
    locked: boolean;
  };
  session: { created_at: string; expires_at: string; audience: string };
  /** The API's own summary: enrolled AND presented. */
  effective: boolean;
};

/**
 * Why `scope` cannot be exercised on this session, or `null` when it can.
 *
 * Total by construction: no session, no grant, no factor and a stale session all resolve to a
 * sentence rather than to a throw, because every caller is rendering a control and a control that
 * threw would take the page with it.
 */
export function refusalFor(session: StaffSession | null, scope: Scope): string | null {
  if (session === null) {
    return "Sign in to act — this desk is behind a staff session.";
  }
  // Enrolment first, then presentation, then the grant. See the module doc: the order is what
  // makes the sentence point at the thing the person can actually fix.
  if (!session.factor.enrolled) {
    return "Every capability is inert until you enrol a second factor.";
  }
  if (!session.factor.presented_on_this_session) {
    return "Present your second factor for this session before acting.";
  }
  if (!session.scopes.includes(scope)) {
    return `You do not hold ${scope}.`;
  }
  return null;
}

/** Whether this session may exercise `scope` right now. */
export function may(session: StaffSession | null, scope: Scope): boolean {
  return refusalFor(session, scope) === null;
}

/**
 * The refusal a whole PAGE gives when the session may not open it.
 *
 * It names the missing capability rather than answering a bare "forbidden". Staff are a tiny known
 * set — nine capabilities and, at launch, one person — so naming the scope is help, not
 * disclosure: the alternative is a page that says no and leaves its only user to guess whether the
 * problem is the grant, the factor, or the clock.
 */
export function pageRefusal(session: StaffSession | null, scope: Scope): string | null {
  return refusalFor(session, scope);
}

/** One entry in the desk's navigation. */
export type NavItem = { href: string; label: string; scope: Scope | null };

/**
 * The whole navigation, in order. `scope: null` means "any live session" — the desk itself and the
 * second-factor page, which must be reachable precisely when nothing else is.
 */
export const NAV: readonly NavItem[] = [
  { href: "/", label: "Desk", scope: null },
  { href: "/moderation", label: "Moderation", scope: "moderation.review" },
  { href: "/appeals", label: "Appeals", scope: "appeal.rule" },
  { href: "/ledger", label: "Ledger", scope: "ledger.read" },
  { href: "/accounts", label: "Accounts", scope: "account.suspend" },
  { href: "/scopes", label: "Capabilities", scope: "scope.grant" },
  { href: "/2fa", label: "Second factor", scope: null },
];

/**
 * The navigation this session should see.
 *
 * Filtered on the GRANT alone, not on `refusalFor`: a holder whose factor is not yet enrolled must
 * still see where their capabilities lead, or the desk would go blank at exactly the moment its
 * only job is to explain why. The pages themselves refuse with the specific reason.
 */
export function navFor(session: StaffSession | null): NavItem[] {
  if (session === null) return [];
  return NAV.filter((item) => item.scope === null || session.scopes.includes(item.scope));
}

/**
 * How long this staff session has left, in whole minutes, or `null` if it has expired or the
 * timestamp is unreadable.
 *
 * The desk shows it because the TTL is twelve hours and ABSOLUTE — there is no renewal on
 * activity, so a session silently reaches its ceiling mid-decision unless something says so.
 */
export function minutesLeft(session: StaffSession | null, now: Date): number | null {
  if (session === null) return null;
  const expires = Date.parse(session.session.expires_at);
  if (Number.isNaN(expires)) return null;
  const minutes = Math.floor((expires - now.getTime()) / 60_000);
  return minutes > 0 ? minutes : null;
}

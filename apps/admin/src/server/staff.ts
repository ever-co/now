// SPDX-License-Identifier: Apache-2.0
/**
 * The typed client for `/v1/staff` — server-only, one function per route.
 *
 * # Every call carries the session, and none of them invent authority
 *
 * The desk never decides what somebody may do. It asks `GET /v1/staff/me` what this session holds,
 * renders accordingly, and lets the API refuse anything it got wrong. That is deliberate: a UI
 * that computed permissions locally would be a second, drifting implementation of `require_scope`,
 * and the wrong half would be the one nobody notices — the half that says yes.
 *
 * # Errors are values, because a queue is not a 500
 *
 * The reads return a discriminated result rather than throwing. A staff member whose factor lapsed
 * mid-shift should see "present your second factor" on the page they are already looking at, not a
 * generic error surface that loses their place. The mutations DO throw on an unexpected status,
 * because a failed decision must never render as a successful one.
 */

import { refusalText } from "./refusal-text";

import { sessionHeader } from "./session";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** A read that either produced a payload, or did not and can say why. */
export type Read<T> = { ok: true; data: T } | { ok: false; status: number; message: string };

/** A refusal the API produced, in the API's own words. */
export class StaffError extends Error {
  readonly status: number;
  constructor(status: number, message: string) {
    super(message);
    this.name = "StaffError";
    this.status = status;
  }
}

async function read<T>(path: string): Promise<Read<T>> {
  let response: Response;
  try {
    response = await fetch(`${API}${path}`, {
      headers: { accept: "application/json", ...sessionHeader() },
    });
  } catch {
    // An unreachable API is not "you are not allowed". Saying so keeps somebody from hunting for a
    // missing grant when the real problem is a pod that is not up.
    return { ok: false, status: 503, message: "The API is unreachable from the admin server." };
  }
  if (!response.ok) {
    return {
      ok: false,
      status: response.status,
      message: refusalText(await response.text(), response.status),
    };
  }
  return { ok: true, data: (await response.json()) as T };
}

async function write<T>(path: string, body: unknown, method = "POST"): Promise<T> {
  const response = await fetch(`${API}${path}`, {
    method,
    headers: {
      accept: "application/json",
      "content-type": "application/json",
      ...sessionHeader(),
    },
    body: JSON.stringify(body),
  });
  if (!response.ok) {
    // The API's own sentence, verbatim. It is written for the person who will read it — "a
    // rejection must carry a reason", "you do not hold that capability" — and replacing it with a
    // generic message here would lose the only actionable half.
    throw new StaffError(response.status, refusalText(await response.text(), response.status));
  }
  return (await response.json()) as T;
}

// ── Who am I, and what is inert ────────────────────────────────────────────────────────────────

/** `GET /v1/staff/me` — the shape `~/authority` reasons over. */
export type Me = {
  account: { id: string; email: string };
  scopes: string[];
  factor: {
    enrolled: boolean;
    presented_on_this_session: boolean;
    recovery_codes_remaining: number;
    locked: boolean;
  };
  session: { created_at: string; expires_at: string; audience: string };
  effective: boolean;
};

export function me(): Promise<Read<Me>> {
  return read<Me>("/v1/staff/me");
}

// ── The second factor (D97, D99) ───────────────────────────────────────────────────────────────

export type Enrolment = {
  provisioning_uri: string;
  /** The ten codes. **This is the only time they exist** — Ever Now keeps only hashes. */
  recovery_codes: string[];
  notice: string;
};

export function beginEnrolment(): Promise<Enrolment> {
  return write<Enrolment>("/v1/staff/2fa/enrol", {});
}

export function confirmEnrolment(code: string): Promise<{ ok: boolean; enrolled: boolean }> {
  return write("/v1/staff/2fa/enrol/confirm", { code, codes_acknowledged: true });
}

export function presentFactor(code: string): Promise<{ ok: boolean; verified: boolean }> {
  return write("/v1/staff/2fa/verify", { code });
}

export function spendRecoveryCode(
  code: string,
): Promise<{ ok: boolean; must_reenrol: boolean; notice: string }> {
  return write("/v1/staff/2fa/recover", { code });
}

// ── Moderation (D85) ───────────────────────────────────────────────────────────────────────────

export type QueueRow = {
  submission_id: string;
  surface: string;
  subject_kind: string;
  subject_id: string;
  content: string;
  verdict: string;
  categories: string[];
  failure_class: string | null;
  priority: number;
  tier: string;
  due_at: string;
  overdue: boolean;
  created_at: string;
};

export type Queue = {
  rows: QueueRow[];
  open: number;
  overdue: number;
  /** `null` means the screen has never answered here — every held row is an outage hold. */
  screen_last_answered_at: string | null;
  screening: boolean;
  policy_version: string | null;
};

export function moderationQueue(limit = 100): Promise<Read<Queue>> {
  return read<Queue>(`/v1/staff/moderation?limit=${limit}`);
}

export type SubmissionDetail = {
  submission_id: string;
  surface: string;
  subject_kind: string;
  subject_id: string;
  content: string;
  state: string;
  created_at: string;
  settled_at: string | null;
  screen: {
    verdict: string;
    categories: string[];
    failure_class: string | null;
    model: string;
    provider: string | null;
    policy_version: string;
    latency_ms: number | null;
    at: string;
  };
  review: {
    state: string;
    priority: number | null;
    tier: string;
    due_at: string | null;
    overdue: boolean;
    decided_by: string | null;
    decided_at: string | null;
    reason: string | null;
  } | null;
  decidable: boolean;
};

export function submission(id: string): Promise<Read<SubmissionDetail>> {
  return read<SubmissionDetail>(`/v1/staff/moderation/${encodeURIComponent(id)}`);
}

export function decide(
  submissionId: string,
  approve: boolean,
  reason: string | null,
): Promise<{ ok: boolean; published: boolean; notice: string }> {
  return write("/v1/staff/moderation", {
    submission_id: submissionId,
    approve,
    reason: reason && reason.trim().length > 0 ? reason.trim() : null,
  });
}

// ── Appeals (D76, D87, D97 §2) ─────────────────────────────────────────────────────────────────

export type AppealRow = {
  id: string;
  slot_id: string;
  seller_handle: string;
  buyer_account_id: string;
  refusal_reason: string;
  state: string;
  ruled_by: string | null;
  ruled_at: string | null;
  ruling_reason: string | null;
  discounts_refusal: boolean;
  created_at: string;
};

export type Appeals = { rows: AppealRow[]; open: number; notice: string; why_empty: string };

export function appeals(limit = 100): Promise<Read<Appeals>> {
  return read<Appeals>(`/v1/staff/appeals?limit=${limit}`);
}

/**
 * One appeal. The `evidence` block is present only when this session also holds `evidence.review`
 * (D82, spec 019 FR-034) — `held: false` is the API saying which scope is missing, not an error.
 */
export type AppealDetail = AppealRow & {
  notice: string;
  evidence:
    | {
        held: true;
        seller_statement: string;
        links: { url_as_submitted: string; submitted_at: string; verified: false }[];
        label: string;
      }
    | { held: false; missing_scope: string; label: string };
};

export function appeal(id: string): Promise<Read<AppealDetail>> {
  return read<AppealDetail>(`/v1/staff/appeals/${encodeURIComponent(id)}`);
}

export function ruleAppeal(
  id: string,
  outcome: "upheld" | "declined",
  reason: string,
): Promise<{ ok: boolean; outcome: string; discounts_refusal: boolean; notice: string }> {
  return write(`/v1/staff/appeals/${encodeURIComponent(id)}`, { outcome, reason });
}

// ── The ledger read ────────────────────────────────────────────────────────────────────────────

export type LedgerPosting = {
  account: string;
  account_kind: string;
  amount_minor: number;
  currency: string;
};

export type LedgerEntry = {
  ulid: string;
  kind: string;
  reference: string | null;
  occurred_at: string;
  hash: string;
  postings: LedgerPosting[];
};

export type Ledger = { entries: LedgerEntry[]; read_only: boolean; notice: string };

export function ledger(filters: { reference?: string; since?: string }): Promise<Read<Ledger>> {
  const query = new URLSearchParams({ limit: "100" });
  if (filters.reference) query.set("reference", filters.reference);
  if (filters.since) query.set("since", filters.since);
  return read<Ledger>(`/v1/staff/ledger/entries?${query.toString()}`);
}

// ── Accounts: suspension and the payout tier ───────────────────────────────────────────────────

export type AccountDetail = {
  id: string;
  email: string;
  handle: string | null;
  created_at: string;
  suspended: boolean;
  suspended_at: string | null;
  suspended_reason: string | null;
  suspended_by: string | null;
  payout_tier: number | null;
  /** Whether this SESSION holds `payout.promote` — the desk draws the tier control only then. */
  may_promote: boolean;
  enforcement_note: string;
};

export function account(id: string): Promise<Read<AccountDetail>> {
  return read<AccountDetail>(`/v1/staff/accounts/${encodeURIComponent(id)}`);
}

export function setSuspended(
  id: string,
  suspended: boolean,
  reason: string,
): Promise<{ ok: boolean; suspended: boolean; notice: string }> {
  return write(`/v1/staff/accounts/${encodeURIComponent(id)}/suspend`, { suspended, reason });
}

export function setPayoutTier(
  id: string,
  tier: number,
  reason: string,
): Promise<{ ok: boolean; from: number; to: number; notice: string }> {
  return write(`/v1/staff/accounts/${encodeURIComponent(id)}/payout-tier`, { tier, reason });
}

// ── Capabilities (D82) ─────────────────────────────────────────────────────────────────────────

export type Grant = {
  account_id: string;
  email: string;
  scope: string;
  granted_by: string;
  granted_at: string;
  revoked_at: string | null;
  revoked_by: string | null;
  /** Live AND backed by an enrolled factor. A granted-but-inert scope is not a capability. */
  effective: boolean;
  factor_enrolled: boolean;
};

export type Grants = { grants: Grant[]; vocabulary: string[] };

export function grants(): Promise<Read<Grants>> {
  return read<Grants>("/v1/staff/scopes");
}

export function changeScope(
  accountId: string,
  scope: string,
  granted: boolean,
  reason: string,
): Promise<{ ok: boolean; changed: boolean; notice: string }> {
  return write("/v1/staff/scopes", {
    account_id: accountId,
    scope,
    granted,
    reason: reason.trim().length > 0 ? reason.trim() : null,
  });
}

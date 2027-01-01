// SPDX-License-Identifier: Apache-2.0
/**
 * The seller workspace console's server half — `/v1/my/workspaces` and `/v1/seller-workspace/*`
 * (spec 034 FR-048, ruling D120).
 *
 * # One caller, the person
 *
 * The console calls the same routes a provider's Ever Ops calls with its credential, but as the
 * signed-in person: the session cookie travels as `x-ever-now-session`, the chosen workspace as
 * `ever-now-workspace`, and an owner-only action's code as `ever-now-second-factor`. Every action exists
 * once, in the API; nothing here decides who may do what — the API refuses, and its sentence is
 * passed through verbatim (`refusalText`), because it names what the person can do about it.
 *
 * # A raw credential is shown once and never kept
 *
 * `mintCredential` returns the token to the action that asked for it, which renders it on the
 * page that answered the form. It is not cached, logged or stored by this module.
 */

import { getCookie } from "@solidjs/start/http";
import type { SettlementTerms } from "~/dashboard/settlement";
import type {
  AuditRow,
  CredentialRow,
  MemberRow,
  PayeeOffer,
  PayeeRow,
  WindowRow,
  WorkspaceAccount,
  WorkspaceListing,
  WorkspaceOverview,
  WorkspaceSale,
  WorkspaceSummary,
  WorkspaceTransfer,
} from "~/dashboard/workspace";
import { pausedAccounts, unrouted } from "~/dashboard/workspace";
import { refusalText } from "./refusal-text";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

function sessionToken(): string | undefined {
  return getCookie("ever_now_session") || undefined;
}

/**
 * What a write came back with: the API's answer, or its refusal in its own words — and, when the
 * refusal carried one, its machine-readable `code`, for the one caller that must tell refusals
 * apart (`resumeAll`).
 */
export type Outcome<T> =
  | { readonly ok: true; readonly value: T }
  | { readonly ok: false; readonly error: string; readonly code?: string };

/** The `code` of a problem document, when the body is one. */
function refusalCode(body: string): string | undefined {
  try {
    const document: unknown = JSON.parse(body);
    const code = (document as { code?: unknown } | null)?.code;
    return typeof code === "string" && code ? code : undefined;
  } catch {
    return undefined;
  }
}

type Call = {
  readonly method?: "GET" | "POST" | "PUT" | "PATCH";
  readonly workspace?: string;
  readonly body?: unknown;
  readonly code?: string;
  /** The version the write is based on: the API refuses it when somebody changed it meanwhile. */
  readonly version?: string;
};

export async function call<T>(path: string, options: Call = {}): Promise<Outcome<T>> {
  const token = sessionToken();
  if (!token) return { ok: false, error: "your session has ended: sign in again" };
  const headers: Record<string, string> = {
    accept: "application/json",
    "x-ever-now-session": token,
  };
  if (options.workspace) headers["ever-now-workspace"] = options.workspace;
  if (options.code) headers["ever-now-second-factor"] = options.code;
  if (options.version) headers["if-match"] = `"${options.version}"`;
  if (options.body !== undefined) headers["content-type"] = "application/json";
  const init: RequestInit = { method: options.method ?? "GET", headers };
  if (options.body !== undefined) init.body = JSON.stringify(options.body);
  const response = await fetch(`${API}${path}`, init);
  const text = await response.text();
  if (!response.ok) {
    const code = refusalCode(text);
    return { ok: false, error: refusalText(text, response.status), ...(code ? { code } : {}) };
  }
  return { ok: true, value: (text ? JSON.parse(text) : null) as T };
}

/** A read the page can render without: `null` when the API refused or is unreachable. */
async function read<T>(path: string, workspace: string): Promise<T | null> {
  try {
    const answer = await call<T>(path, { workspace });
    return answer.ok ? answer.value : null;
  } catch {
    return null;
  }
}

/** The workspaces the person belongs to, and the invitations waiting for them. */
export async function myWorkspaces(): Promise<{
  workspaces: WorkspaceSummary[];
  invitations: WorkspaceSummary[];
} | null> {
  try {
    const answer = await call<{ workspaces: WorkspaceSummary[]; invitations: WorkspaceSummary[] }>(
      "/v1/my/workspaces",
    );
    return answer.ok ? answer.value : null;
  } catch {
    return null;
  }
}

/** The API's page size for the accounts list, and its ceiling. */
const ACCOUNTS_PAGE = 200;
/**
 * More pages than any workspace has: the API caps a workspace at 1,000 accounts. The bound is
 * what stops a cursor that never ends from holding the request open.
 */
const ACCOUNTS_PAGES = 20;

/**
 * Every account of the workspace, page by page — or `null` when any page could not be read.
 *
 * `null`, not what was read so far: a partial list looks exactly like a short one, and "nothing
 * left to route" or "0 resumed" concluded from it would be a false "done".
 */
async function allAccounts(workspace: string): Promise<WorkspaceAccount[] | null> {
  const accounts: WorkspaceAccount[] = [];
  let cursor: string | null = null;
  for (let page = 0; page < ACCOUNTS_PAGES; page++) {
    const after: string = cursor ? `&cursor=${encodeURIComponent(cursor)}` : "";
    const answer: { accounts: WorkspaceAccount[]; next_cursor?: string | null } | null = await read(
      `/v1/seller-workspace/accounts?limit=${ACCOUNTS_PAGE}${after}`,
      workspace,
    );
    if (!answer || !Array.isArray(answer.accounts)) return null;
    accounts.push(...answer.accounts);
    if (!answer.next_cursor) return accounts;
    cursor = answer.next_cursor;
  }
  return null;
}

/**
 * Everything the console shows for one workspace, read in parallel.
 *
 * `accounts` is `null` when they could not all be read: a page failed, or the list is shorter
 * than the overview's own count says it is. The page shows that as a failure; nothing treats it as
 * an empty workspace.
 */
export async function workspaceDesk(workspace: string): Promise<{
  overview: WorkspaceOverview | null;
  accounts: WorkspaceAccount[] | null;
  payees: PayeeRow[];
  unavailable: {
    payees: boolean;
    offers: boolean;
    credentials: boolean;
    members: boolean;
    audit: boolean;
    sales: boolean;
    transfers: boolean;
  };
  offers: PayeeOffer[];
  credentials: CredentialRow[];
  members: MemberRow[];
  audit: AuditRow[];
  sales: WorkspaceSale[];
  transfers: WorkspaceTransfer[];
}> {
  const [overview, accounts, payees, offers, credentials, members, audit, sales, transfers] =
    await Promise.all([
      read<WorkspaceOverview>("/v1/seller-workspace", workspace),
      allAccounts(workspace),
      read<{ payees: PayeeRow[] }>("/v1/seller-workspace/payees", workspace),
      read<{ payees: PayeeOffer[] }>("/v1/seller-workspace/payees/available", workspace),
      read<{ credentials: CredentialRow[] }>("/v1/seller-workspace/credentials", workspace),
      read<{ members: MemberRow[] }>("/v1/seller-workspace/members", workspace),
      read<{ audit: AuditRow[] }>("/v1/seller-workspace/audit?limit=50", workspace),
      read<{ slots: WorkspaceSale[] }>("/v1/seller-workspace/slots?limit=50", workspace),
      read<{ payouts: WorkspaceTransfer[] }>("/v1/seller-workspace/payouts?limit=50", workspace),
    ]);
  return {
    overview,
    // Fewer accounts than the overview counts is a list that did not all arrive.
    accounts:
      accounts !== null && overview !== null && accounts.length < overview.accounts
        ? null
        : accounts,
    unavailable: {
      payees: !payees,
      offers: !offers,
      credentials: !credentials,
      members: !members,
      audit: !audit,
      sales: !sales,
      transfers: !transfers,
    },
    payees: payees?.payees ?? overview?.payees ?? [],
    offers: offers?.payees ?? [],
    credentials: credentials?.credentials ?? [],
    members: members?.members ?? [],
    audit: audit?.audit ?? [],
    sales: sales?.slots ?? [],
    transfers: transfers?.payouts ?? [],
  };
}

/** One account's listing and windows, for its editor. */
export async function accountDesk(
  workspace: string,
  account: string,
): Promise<{ listing: WorkspaceListing | null; windows: WindowRow[] | null }> {
  const [listing, availability] = await Promise.all([
    read<WorkspaceListing>(
      `/v1/seller-workspace/accounts/${encodeURIComponent(account)}/listing`,
      workspace,
    ),
    read<{ windows: WindowRow[] }>(
      `/v1/seller-workspace/accounts/${encodeURIComponent(account)}/availability`,
      workspace,
    ),
  ]);
  return { listing, windows: availability?.windows ?? null };
}

export function createWorkspace(name: string): Promise<Outcome<{ workspace: { id: string } }>> {
  return call("/v1/my/workspaces", {
    method: "POST",
    body: { name, accept_seller_terms: true },
  });
}

/**
 * Accepts a pending invitation as the signed-in person. `acceptTerms` is the owner's acceptance of
 * the seller terms for a workspace that was set up for them (spec 045 FR-007): the API refuses an
 * owner's accept without it, and ignores it on anybody else's.
 */
export function acceptInvitation(
  workspace: string,
  acceptTerms: boolean,
): Promise<Outcome<{ workspace_id: string; role: string }>> {
  return call(`/v1/my/workspaces/${encodeURIComponent(workspace)}/accept`, {
    method: "POST",
    body: acceptTerms ? { accept_seller_terms: true } : {},
  });
}

/**
 * Accepts a pending invitation from the page's form. For a workspace set up for its owner
 * (`takeover`) the box that accepts the Terms of Service must have been ticked: the API refuses
 * an owner's accept without it, and this says so in the page's own words first, with no call made.
 */
export function acceptFromForm(
  workspace: string,
  takeover: boolean,
  termsTicked: boolean,
): Promise<Outcome<{ workspace_id: string; role: string }>> {
  if (takeover && !termsTicked) {
    return Promise.resolve({ ok: false, error: "Tick the box to accept the Terms of Service." });
  }
  return acceptInvitation(workspace, takeover);
}

/** What could not be done because the accounts could not be read. */
const UNREAD = "The accounts could not be read just now, so nothing was changed. Try again.";

/**
 * Routes every account that has no payee to `payee`: the account editor's own write, once per
 * account, so thirty-eight accounts are one form rather than thirty-eight. The payee must be one
 * the workspace holds that can receive payouts now — read again here, so it does not depend on
 * what the page offered. Stops at the first refusal and says how far it got.
 */
export async function routeAll(
  workspace: string,
  payee: string,
): Promise<Outcome<{ changed: number }>> {
  const desk = await workspaceDesk(workspace);
  if (desk.accounts === null) return { ok: false, error: UNREAD };
  if (desk.unavailable.payees)
    return { ok: false, error: "Payees could not be loaded. Try again." };
  const chosen = desk.payees.find((row) => row.id === payee);
  if (!chosen) return { ok: false, error: "Choose one of this workspace's payees." };
  if (!chosen.kyc.can_receive) {
    return {
      ok: false,
      error: `${chosen.label} cannot receive payouts yet. Finish its onboarding, then route the accounts to it.`,
    };
  }
  let routed = 0;
  for (const account of unrouted(desk.accounts)) {
    const done = await routeAccount(workspace, account.id, payee);
    if (!done.ok) {
      return {
        ok: false,
        error: `${routed} routed, then @${account.handle}: ${done.error}`,
      };
    }
    routed += 1;
  }
  return { ok: true, value: { changed: routed } };
}

/** What "Resume selling on all" did, from the API's own answers. */
export type Resumed = {
  /** Put on sale. */
  readonly changed: number;
  /**
   * Left paused because the API wants a payee that can receive first: `409 payee_required` (no
   * payee) or `409 payee_cannot_receive` (its onboarding is not finished).
   */
  readonly waiting: number;
  /** Refused for any other reason: the account, and the API's sentence. */
  readonly failed: string[];
};

/**
 * Resumes every paused account: the account editor's own "Resume selling", once per account.
 *
 * Which accounts may go on sale is the API's decision, not this function's. An account with no
 * payee that can receive is refused there; that is counted as waiting and the next account is
 * tried. Any other refusal is kept with its account and the loop goes on too: one account's
 * refusal is not a reason to leave the rest paused.
 */
export async function resumeAll(workspace: string): Promise<Outcome<Resumed>> {
  const desk = await workspaceDesk(workspace);
  if (desk.accounts === null) return { ok: false, error: UNREAD };
  let changed = 0;
  let waiting = 0;
  const failed: string[] = [];
  for (const account of pausedAccounts(desk.accounts)) {
    const done = await setAccountState(workspace, account.id, { paused: false });
    if (done.ok) changed += 1;
    else if (done.code === "payee_required" || done.code === "payee_cannot_receive") waiting += 1;
    else failed.push(`@${account.handle}: ${done.error}`);
  }
  return { ok: true, value: { changed, waiting, failed } };
}

/** What enrolling a second factor answers with, once: the seed's URI and ten recovery codes. */
export type SecondFactorEnrolment = {
  readonly provisioning_uri: string;
  readonly recovery_codes: string[];
};

/**
 * Begins enrolling the signed-in person's second factor. `code` is their CURRENT code, needed only
 * to replace a factor that is already live. The seed and the recovery codes are returned to the
 * action that asked, which renders them on the page that answered the form; nothing here keeps,
 * logs or caches them.
 */
export function enrolSecondFactor(code: string): Promise<Outcome<SecondFactorEnrolment>> {
  return call("/v1/my/second-factor/enrol", { method: "POST", ...(code ? { code } : {}) });
}

/** Completes the enrolment with a live code from the authenticator that took the seed. */
export function confirmSecondFactor(
  code: string,
  codesAcknowledged: boolean,
): Promise<Outcome<{ enrolled: boolean }>> {
  return call("/v1/my/second-factor/confirm", {
    method: "POST",
    body: { code, codes_acknowledged: codesAcknowledged },
  });
}

/**
 * Spends one recovery code as the signed-in person, who has lost their authenticator. It turns
 * the second factor OFF and signs every other session of the account out; the answer says how
 * many. The code is sent once and kept nowhere here.
 */
export function recoverSecondFactor(
  code: string,
): Promise<Outcome<{ enrolled: boolean; sessions_signed_out: number }>> {
  return call("/v1/my/second-factor/recover", { method: "POST", body: { code } });
}

export function mintCredential(
  workspace: string,
  name: string,
  scopes: string[],
  code: string,
): Promise<Outcome<{ token: string; prefix: string; name: string }>> {
  return call("/v1/seller-workspace/credentials", {
    method: "POST",
    workspace,
    code,
    body: { name, scopes },
  });
}

export function revokeCredential(
  workspace: string,
  id: string,
  code: string,
): Promise<Outcome<unknown>> {
  return call(`/v1/seller-workspace/credentials/${encodeURIComponent(id)}/revoke`, {
    method: "POST",
    workspace,
    code,
  });
}

export function inviteMember(
  workspace: string,
  email: string,
  role: string,
  code: string,
): Promise<Outcome<unknown>> {
  return call("/v1/seller-workspace/members", {
    method: "POST",
    workspace,
    code,
    body: { email, role },
  });
}

export function onboardPayee(
  workspace: string,
  country: string,
  code: string,
): Promise<Outcome<{ url: string }>> {
  return call("/v1/seller-workspace/payees/onboard", {
    method: "POST",
    workspace,
    code,
    body: { country },
  });
}

export function attachPayee(
  workspace: string,
  payee: string,
  terms: string,
  code: string,
): Promise<Outcome<unknown>> {
  return call("/v1/seller-workspace/payees", {
    method: "POST",
    workspace,
    code,
    body: { payee_id: payee, accept_terms_version: terms },
  });
}

export function detachPayee(
  workspace: string,
  payee: string,
  code: string,
): Promise<Outcome<unknown>> {
  return call(`/v1/seller-workspace/payees/${encodeURIComponent(payee)}/detach`, {
    method: "POST",
    workspace,
    code,
  });
}

/**
 * Changes what a buyer of this account gets (spec 039), and nothing else of its listing: the terms the
 * API asks for in every write are sent as they are read now, under the version they were read at.
 */
export async function setSettlement(
  workspace: string,
  account: string,
  terms: SettlementTerms,
): Promise<Outcome<unknown>> {
  const path = `/v1/seller-workspace/accounts/${encodeURIComponent(account)}/listing`;
  const listing = await call<WorkspaceListing>(path, { workspace });
  if (!listing.ok) return listing;
  const { block_minutes, floor_minor, currency, lead_minutes, escrow, version } = listing.value;
  return call(path, {
    method: "PUT",
    workspace,
    version,
    body: { block_minutes, floor_minor, currency, lead_minutes, escrow, ...terms },
  });
}

export function routeAccount(
  workspace: string,
  account: string,
  payee: string,
): Promise<Outcome<unknown>> {
  return call(`/v1/seller-workspace/accounts/${encodeURIComponent(account)}/payee`, {
    method: "PUT",
    workspace,
    body: { payee_id: payee },
  });
}

export function setAccountState(
  workspace: string,
  account: string,
  state: { paused?: boolean; deactivated?: boolean },
): Promise<Outcome<unknown>> {
  return call(`/v1/seller-workspace/accounts/${encodeURIComponent(account)}`, {
    method: "PATCH",
    workspace,
    body: state,
  });
}

export function pushAvailability(
  workspace: string,
  account: string,
  windows: { start: string; end: string; capacity: number }[],
): Promise<Outcome<{ conflicts: { start_at: string; reason: string }[] }>> {
  return call(`/v1/seller-workspace/accounts/${encodeURIComponent(account)}/availability`, {
    method: "PUT",
    workspace,
    body: { windows },
  });
}

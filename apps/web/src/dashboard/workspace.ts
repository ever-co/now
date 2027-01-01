// SPDX-License-Identifier: Apache-2.0
/**
 * The seller workspace console's view half (spec 034 FR-048): the shapes the API answers with, and
 * the few pure decisions the page makes on them — which accounts a filter keeps, and how a pasted
 * list of operator windows becomes a push.
 *
 * Pure on purpose, like `~/dashboard/payouts`: the page renders what these return, and the unit
 * tests hold the decisions without a server, a session or a browser.
 */

/** A workspace the person belongs to (or is invited to), as `/v1/my/workspaces` lists it. */
export type WorkspaceSummary = {
  readonly id: string;
  readonly name: string;
  readonly role?: string;
  readonly suspended?: boolean;
  /** False only for a workspace that was set up for its owner, who has not accepted yet (spec 045). */
  readonly seller_terms_accepted?: boolean;
};

/** Whether the signed-in person can pass an owner-only action's second factor. */
export type SecondFactorState = {
  readonly available: boolean;
  readonly enrolled: boolean;
  readonly staff?: boolean;
  /** How many recovery codes of the current set can still be spent. A count, never a code. */
  readonly recovery_codes_left?: number;
};

/** "{n} recovery codes" as a person reads it. */
export function codesLeft(left: number): string {
  return left === 1 ? "1 recovery code" : `${left} recovery codes`;
}

export type WorkspaceOverview = {
  readonly workspace: {
    id: string;
    name: string;
    platform_entity: string;
    suspended: boolean;
    seller_terms_accepted?: boolean;
  };
  readonly accounts: number;
  readonly limits: { accounts: number };
  readonly payees: PayeeRow[];
  readonly caller: { kind: string; role?: string; second_factor?: SecondFactorState };
};

export type WorkspaceAccount = {
  readonly id: string;
  readonly handle: string | null;
  readonly kind: string | null;
  readonly paused: boolean;
  readonly deactivated: boolean;
  readonly suspended: boolean;
  readonly payee: string | null;
  readonly listing_version: string | null;
};

export type PayeeStanding = {
  readonly can_receive: boolean;
  readonly onboarding_complete: boolean;
  readonly blocked_reason: string | null;
  readonly requirements_due: string[];
};

export type PayeeRow = {
  readonly id: string;
  readonly kind: "own" | "seller_of_record";
  readonly label: string;
  readonly kyc: PayeeStanding;
  readonly accounts_routed: number;
  readonly held_by_owner: boolean;
};

export type PayeeOffer = {
  readonly id: string;
  readonly label: string;
  readonly kyc: PayeeStanding;
  readonly terms: { version: string; text: string };
};

export type CredentialRow = {
  readonly id: string;
  readonly name: string;
  readonly prefix: string;
  readonly scopes: string[];
  readonly created_at: string;
  readonly last_used_at: string | null;
  readonly revoked_at: string | null;
};

export type MemberRow = {
  readonly account_id: string;
  readonly email: string | null;
  readonly role: string;
  readonly accepted: boolean;
};

export type AuditRow = {
  readonly id: number;
  readonly actor_kind: string;
  readonly action: string;
  readonly target: string | null;
  readonly at: string;
};

export type WorkspaceSale = {
  readonly slot_id: string;
  readonly seller_handle: string;
  readonly sale_type: string;
  readonly scheduled_start: string;
  readonly amount_minor: number;
  readonly charged_minor: number | null;
  readonly currency: string;
  /** The gate: none | pending | released | disputed | refunded | void. */
  readonly release_state: string;
};

export type WorkspaceTransfer = {
  readonly id: string;
  readonly seller_handle: string;
  readonly amount_minor: number;
  readonly currency: string;
  readonly booked_at: string;
  readonly rail_state: string;
  readonly payee_id: string | null;
};

export type WorkspaceListing = {
  readonly block_minutes: number;
  readonly floor_minor: number;
  readonly currency: string;
  readonly lead_minutes: number;
  readonly escrow: boolean;
  readonly paused: boolean;
  readonly start_rule: "queue" | "operator_slots";
  readonly mode: "auction" | "fixed_price";
  /** Whether a sale is one block of time, or hours used over weeks (spec 039). */
  readonly settlement: "block" | "pool";
  readonly pool_validity_days: number | null;
  readonly version: string;
};

export type WindowRow = {
  readonly start: string;
  readonly end: string;
  readonly capacity: number;
  readonly booked: number;
  readonly held: number;
  readonly free: number;
};

/** The closed scope vocabulary a credential is minted with (FR-011), with what each lets it do. */
export const WORKSPACE_SCOPES: readonly { token: string; label: string }[] = [
  { token: "accounts.write", label: "Create accounts; pause and deactivate them" },
  { token: "listing.write", label: "Write profiles and listings" },
  { token: "availability.write", label: "Push operator windows" },
  { token: "webhooks.write", label: "Register and disable webhook endpoints" },
  { token: "events.read", label: "Read the workspace's events" },
  { token: "payouts.route", label: "Choose each account's payee among yours" },
  { token: "payouts.read", label: "Read sales and payouts" },
  { token: "usage.write", label: "Post usage reports" },
  { token: "trial.decide", label: "Decide trial applications" },
];

/** Use one status for the row and its filter, including accounts that cannot sell. */
export function accountStatus(account: WorkspaceAccount) {
  if (account.deactivated) return "Deactivated";
  if (account.suspended) return "Suspended";
  if (!account.handle || account.listing_version === null) return "Unlisted";
  return account.paused ? "Paused" : "Selling";
}

/** What the accounts list may be narrowed by (FR-048). Absent means "any". */
export type AccountFilter = {
  readonly handle?: string | undefined;
  readonly kind?: string | undefined;
  readonly paused?: "yes" | "no" | "suspended" | "deactivated" | "unlisted" | undefined;
  readonly payee?: string | undefined;
};

/**
 * The accounts a filter keeps. `payee: "none"` keeps the accounts with no route — the ones whose
 * sales would wait for one (spec 034: an unrouted workspace account is not paid).
 */
export function filterAccounts(
  accounts: readonly WorkspaceAccount[],
  filter: AccountFilter,
): WorkspaceAccount[] {
  return accounts.filter((account) => {
    if (filter.handle && !account.handle?.toLowerCase().includes(filter.handle.toLowerCase()))
      return false;
    if (filter.kind && account.kind !== filter.kind) return false;
    if (filter.paused) {
      const expected =
        filter.paused === "yes" ? "paused" : filter.paused === "no" ? "selling" : filter.paused;
      if (accountStatus(account).toLowerCase() !== expected) return false;
    }
    if (filter.payee === "none" && account.payee !== null) return false;
    if (filter.payee && filter.payee !== "none" && account.payee !== filter.payee) return false;
    return true;
  });
}

/** A pasted window list, parsed — or the line that could not be read, in words. */
export type ParsedWindows =
  | { readonly ok: true; readonly windows: { start: string; end: string; capacity: number }[] }
  | { readonly ok: false; readonly error: string };

/**
 * Parses one window per line: `start, end, capacity` — RFC 3339 instants and a whole number, e.g.
 * `2026-11-02T09:00:00Z, 2026-11-02T12:00:00Z, 2`. Blank lines and `#` comments are skipped. The
 * API owns every rule about windows (length, alignment, horizon, overlaps); this only turns text
 * into the body it judges, and refuses text that is not three fields.
 */
export function parseWindows(text: string): ParsedWindows {
  const windows: { start: string; end: string; capacity: number }[] = [];
  const lines = text.split(/\r?\n/);
  for (let index = 0; index < lines.length; index++) {
    const line = (lines[index] ?? "").trim();
    if (!line || line.startsWith("#")) continue;
    const fields = line.split(",").map((field) => field.trim());
    const [start, end, capacity] = fields;
    const instant = (value: string | undefined) =>
      value !== undefined &&
      /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}(:\d{2})?(Z|[+-]\d{2}:\d{2})$/.test(value);
    if (fields.length !== 3 || !instant(start) || !instant(end) || !/^\d+$/.test(capacity ?? "")) {
      return {
        ok: false,
        error: `line ${index + 1} is not "start, end, capacity" (RFC 3339 instants and a whole number)`,
      };
    }
    // `09:00Z` and `09:00:00Z` are the same instant; the API's parser wants the seconds.
    const withSeconds = (value: string) =>
      value.replace(/T(\d{2}:\d{2})(?=Z$|[+-]\d{2}:\d{2}$)/, "T$1:00");
    windows.push({
      start: withSeconds(start as string),
      end: withSeconds(end as string),
      capacity: Number(capacity),
    });
  }
  return { ok: true, windows };
}

/** The windows as the editor shows them back: one line each, in the format it reads. */
export function windowsText(windows: readonly WindowRow[]): string {
  return windows.map((window) => `${window.start}, ${window.end}, ${window.capacity}`).join("\n");
}

/**
 * A sale's release state as the sales table shows it. `void` — the capture was declined, so the
 * block was never paid for — reads "Not paid", as on the dashboard; the rest are shown as stored
 * (spec 033).
 */
export function releaseWords(state: string): string {
  return state === "void" ? "Not paid" : state;
}

/** A payee's state in one sentence. */
export function payeeState(payee: { kyc: PayeeStanding }): string {
  if (payee.kyc.can_receive) return "Receiving payouts";
  if (payee.kyc.blocked_reason) return `Blocked: ${payee.kyc.blocked_reason}`;
  if (!payee.kyc.onboarding_complete) return "Onboarding not finished";
  return "Waiting for the payment rail";
}

// ── Taking a workspace over (spec 047) ────────────────────────────────────────────────

/**
 * Whether a pending invitation is a workspace that was set up FOR this person — they are its
 * owner, and accepting it is also where they accept the seller terms — rather than an ordinary
 * invitation to somebody else's.
 */
export function isTakeover(invitation: Pick<WorkspaceSummary, "role">): boolean {
  return invitation.role === "owner";
}

/** One thing an owner still has to do before the workspace sells and is paid, or has done. */
export type SetupStep = {
  readonly key: "terms" | "payee" | "route" | "resume";
  readonly done: boolean;
  /** What it is, as a short phrase. */
  readonly title: string;
  /** What is left to do, or what was done, in one sentence. */
  readonly detail: string;
  /** Where on this page it is done, when it is not done yet. */
  readonly href?: string;
};

/** The accounts that sell under a handle and are not deactivated: the ones the steps are about. */
function selling(accounts: readonly WorkspaceAccount[]): WorkspaceAccount[] {
  return accounts.filter(
    (account) => account.handle !== null && !account.deactivated && !account.suspended,
  );
}

/** The accounts whose sales have nowhere to be paid: no payee routed. */
export function unrouted(accounts: readonly WorkspaceAccount[]): WorkspaceAccount[] {
  return selling(accounts).filter((account) => account.payee === null);
}

/** The accounts that are listed and not on sale. */
export function pausedAccounts(accounts: readonly WorkspaceAccount[]): WorkspaceAccount[] {
  return selling(accounts).filter((account) => accountStatus(account) === "Paused");
}

/**
 * The paused accounts a resume can put on sale: the ones routed to a payee that can receive
 * payouts now.
 *
 * A sale needs somewhere for the seller's share to go, and the API refuses to put an account on
 * sale without it (`409 payee_required`, or `409 payee_cannot_receive` for a payee whose
 * onboarding is not finished), as the roster import does for a route (spec 045 FR-016).
 *
 * This is what the page SAYS before the button is pressed. What happens is the API's answer,
 * account by account.
 */
export function resumable(
  accounts: readonly WorkspaceAccount[],
  payees: readonly PayeeRow[],
): WorkspaceAccount[] {
  const payable = new Set(receiving(payees).map((payee) => payee.id));
  return pausedAccounts(accounts).filter(
    (account) => account.payee !== null && payable.has(account.payee),
  );
}

/** The payees that can be paid now: the only ones the route forms offer. */
export function receiving<T extends { kyc: PayeeStanding }>(payees: readonly T[]): T[] {
  return payees.filter((payee) => payee.kyc.can_receive);
}

const count = (n: number, one: string, many: string) => `${n} ${n === 1 ? one : many}`;

/**
 * What stands between an owner and a workspace that sells and is paid, in the order it has to be
 * done: the seller terms, a payee that can
 * receive, every account routed to one, and nothing left paused.
 *
 * Empty for anyone but the owner: an admin or a member cannot do any of it, and a list of things
 * somebody else must do is not theirs to be shown as a to-do.
 *
 * `accounts` is `null` when the accounts could not be read, or not all of them. The two steps
 * that are about the accounts are then NOT done, and say so: "every account is routed" must never
 * be concluded from a list that failed to arrive.
 */
export function setupSteps(
  overview: WorkspaceOverview | null | undefined,
  payees: readonly PayeeRow[],
  accounts: readonly WorkspaceAccount[] | null,
): SetupStep[] {
  if (overview?.caller.role !== "owner") return [];
  const receiving = payees.some((payee) => payee.kyc.can_receive);
  const known = accounts !== null;
  const waiting = unrouted(accounts ?? []);
  const paused = pausedAccounts(accounts ?? []);
  const unread = "The accounts could not be read just now, so this is not known. Reload the page.";
  return [
    {
      key: "terms",
      done: overview.workspace.seller_terms_accepted !== false,
      title: "Seller terms",
      detail:
        overview.workspace.seller_terms_accepted === false
          ? "Accept the terms for this workspace."
          : "Accepted for all accounts.",
    },
    {
      key: "payee",
      done: receiving,
      title: "Payee",
      detail: receiving
        ? "A payee is attached and can receive payouts."
        : payees.length > 0
          ? "A payee is attached and cannot receive payouts yet. Finish its onboarding."
          : "Add your own payee or choose one offered to this workspace.",
      href: "#workspace-payees",
    },
    {
      key: "route",
      done: known && waiting.length === 0,
      title: "Payout routes",
      detail: !known
        ? unread
        : waiting.length === 0
          ? "Every account is routed to a payee."
          : `${count(waiting.length, "account has", "accounts have")} no payee. Assign a payee before resuming sales. Any existing proceeds stay owed.`,
      href: "#workspace-payees",
    },
    {
      key: "resume",
      done: known && paused.length === 0,
      title: "On sale",
      detail: !known
        ? unread
        : paused.length === 0
          ? "No listings are paused."
          : `${count(paused.length, "account is", "accounts are")} listed and paused. Buyers can see the price but cannot buy yet.`,
      href: "#workspace-accounts",
    },
  ];
}

/**
 * The setup key inside a provisioning URI (`otpauth://totp/…?secret=KEY&…`): what a person types
 * into an authenticator that cannot follow the link. `null` when the URI carries none.
 */
export function setupKey(provisioningUri: string): string | null {
  const query = provisioningUri.split("?")[1] ?? "";
  const secret = new URLSearchParams(query).get("secret");
  return secret && /^[A-Z2-7]+=*$/i.test(secret) ? secret : null;
}

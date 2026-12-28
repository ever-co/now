// SPDX-License-Identifier: Apache-2.0
/**
 * The Gauzy time feed's view half (spec 041 FR-014, FR-003): the shapes `/v1/seller-workspace/gauzy`
 * and `/v1/my/gauzy` answer with (`summary_json` in `crates/api/src/gauzy.rs`, snake_case on the
 * wire), and the few pure decisions the console makes on them — whether the feed is on at all,
 * which workers the mapping table lists, and what a posted form becomes on its way to the API.
 *
 * Pure on purpose, like `~/dashboard/workspace`: the panel renders what these return, and the unit
 * tests hold the decisions without a server, a session or a browser.
 *
 * # Off is a sentence, not an error
 *
 * With `EVER_NOW_GAUZY` unset the API mounts none of the ten routes, so a read answers the router's own
 * `404` — a problem document whose `detail` is "not found" and which carries NO `code` (the problem
 * layer lifts a code only from a refusal that was written with one). Every refusal the Gauzy
 * routes write themselves names its code (`gauzy_not_connected: …`, `workspace_not_found: …`), so a
 * code-less `404` is exactly "this deployment has no Gauzy feed", and the console says that in a
 * sentence instead of putting a refusal in a red box.
 *
 * # The refresh token
 *
 * It travels once, from the password field to the API, and is never read back: no answer carries
 * it, and {@link takeToken} lifts it out of the posted form before anything else runs, so the
 * no-JavaScript path's `flash` cookie — which SolidStart fills with the posted fields beside the
 * result — never holds it.
 */

import { refusalText } from "../server/refusal-text";
import type { Outcome } from "../server/workspace";

/** The connection as the read and the connect answer it. The token is never in it. */
export type GauzyConnection = {
  readonly id: string;
  readonly api_url: string;
  readonly tenant_id: string;
  readonly organization_id: string;
  readonly default_project_id: string | null;
  /** `active` | `needs_credentials` | `disabled`. */
  readonly status: string;
  /** Why it is not `active`, in the API's words. */
  readonly status_reason: string | null;
  readonly status_since: string;
  /** When a write last reached Gauzy; `null` before the first. */
  readonly last_write_at: string | null;
};

/** One record waiting for a person: `needs_mapping`, `parked` or `blocked_by_existing_time`. */
export type GauzyAttention = {
  readonly record_key: string;
  readonly state: string;
  readonly worker_kind: string;
  readonly worker_ref: string;
  /** `YYYY-MM-DD`. */
  readonly billing_day: string;
  readonly minutes: number;
  /** Why, in Gauzy's sanitised words or the connector's own sentence. */
  readonly reason: string | null;
};

/** One worker mapped to a Gauzy employee. */
export type GauzyMapping = {
  readonly worker_kind: string;
  readonly worker_ref: string;
  readonly employee_id: string;
  readonly project_id: string | null;
};

/**
 * Where the read's page of waiting records sits (`attention_page`): the cursor of the page before
 * it and of the page after it, `null` at either end. Absent from an API that predates paging.
 */
export type GauzyAttentionPage = {
  readonly limit: number;
  readonly previous: string | null;
  readonly next: string | null;
};

/** The read of a connected feed. */
export type GauzyRead = {
  readonly connection: GauzyConnection;
  /** Waiting to be written, the held ones included. */
  readonly backlog: number;
  /** Of the backlog, held until the buyer's refusal window closes. */
  readonly held_for_refusal_window: number;
  readonly written: number;
  readonly corrected_to_zero: number;
  readonly needs_mapping: number;
  readonly parked: number;
  readonly blocked_by_existing_time: number;
  /** One page of them, oldest first, at most fifty ({@link GauzyAttentionPage}). */
  readonly attention: readonly GauzyAttention[];
  readonly attention_page?: GauzyAttentionPage;
  readonly mappings: readonly GauzyMapping[];
  /**
   * Whether the reader may change the feed (an owner or admin, or the seller on its own feed). The
   * employee list is asked for only then: it can spend the connector user's token, and only the
   * forms a writer sees use it.
   */
  readonly can_write?: boolean;
};

/** What the console knows about the feed before it renders anything. */
export type GauzyFeed =
  /** The deployment runs without the Gauzy plugin: every route answers the router's `404`. */
  | { readonly kind: "off" }
  /** The read was refused, or the API did not answer — in a sentence. */
  | { readonly kind: "unread"; readonly error: string }
  /** On, and nothing connected yet. */
  | { readonly kind: "none" }
  | {
      readonly kind: "connected";
      readonly read: GauzyRead;
      /** The organisation's employees for the mapping picker, or why the id is typed instead. */
      readonly employees?: GauzyEmployeeList;
    };

/** The sentence a deployment without the plugin gets, on the read and on any write. */
export const GAUZY_OFF = "The Gauzy feed is not enabled on this deployment.";

/** The posted field names, shared by the forms and the server half that reads them. */
export const GAUZY_FIELDS = {
  /** The workspace id; empty for the seller's own feed. */
  scope: "w",
  apiUrl: "api_url",
  tenant: "tenant_id",
  organization: "organization_id",
  defaultProject: "default_project_id",
  token: "refresh_token",
  workerKind: "worker_kind",
  workerRef: "worker_ref",
  employee: "employee_id",
  /** "Or another employee id": beside the picker, for anyone the list does not hold. */
  employeeOther: "employee_other",
  project: "project_id",
} as const;

/** The three kinds of worker a mapping names, with the label the forms show. */
export const GAUZY_WORKER_KINDS: readonly { token: string; label: string }[] = [
  { token: "account", label: "Account" },
  { token: "member", label: "Team member" },
  { token: "instance", label: "Agent instance" },
];

/** How many employees the connect answer carries back to the page (see `connectedSummary`). */
export const EMPLOYEES_SHOWN = 10;

/** The longest employee name the connect answer carries back, in characters. */
const EMPLOYEE_NAME_MAX = 40;

/** The longest employee id it carries back whole: a Gauzy id is a 36-character UUID. */
const EMPLOYEE_ID_MAX = 64;

/**
 * What the listed employees may cost in the no-JS `flash` cookie, URL-encoded. Per-field caps count
 * characters, and a character can encode to nine bytes, so the list is also held to a byte budget:
 * with the posted fields and SolidStart's envelope the cookie stays well under the 4 KB a browser
 * keeps.
 */
export const EMPLOYEES_BUDGET = 1_500;

/** Whether a refusal is the router's own `404`: a problem document with no `code`. */
export function isFeedOff(status: number, body: string): boolean {
  if (status !== 404) return false;
  const raw = body.trim();
  if (!raw) return true;
  try {
    const document = JSON.parse(raw) as unknown;
    if (typeof document !== "object" || document === null || Array.isArray(document)) return true;
    const { code } = document as { code?: unknown };
    return typeof code !== "string" || !code;
  } catch {
    // A plain-text body: only the router's own "not found" is the feed being off; a named
    // refusal (`gauzy_not_connected: …`) starts with its code.
    return !/^[a-z][a-z_]*:/.test(raw);
  }
}

/** The sentence for a refused write: the off sentence for a missing route, else the API's own. */
export function refusalOf(status: number, body: string): string {
  return isFeedOff(status, body) ? GAUZY_OFF : refusalText(body, status);
}

function isRead(value: unknown): value is GauzyRead {
  if (typeof value !== "object" || value === null) return false;
  const read = value as Partial<GauzyRead>;
  return (
    typeof read.connection === "object" &&
    read.connection !== null &&
    typeof read.connection.status === "string" &&
    Array.isArray(read.attention) &&
    Array.isArray(read.mappings)
  );
}

/**
 * What the read answered, as the panel's four states.
 *
 * `200` with `connection: null` is "on, nothing connected"; `200` with a connection is the feed; a
 * code-less `404` is the plugin being off ({@link isFeedOff}); anything else is the API's refusal,
 * which the panel prints as it was written.
 */
export function feedFrom(status: number, body: string): GauzyFeed {
  if (status >= 200 && status < 300) {
    let parsed: unknown;
    try {
      parsed = JSON.parse(body);
    } catch {
      return { kind: "unread", error: "the Gauzy feed answered in a shape this page cannot read" };
    }
    if (typeof parsed === "object" && parsed !== null && "connection" in parsed) {
      if ((parsed as { connection: unknown }).connection === null) return { kind: "none" };
      if (isRead(parsed)) return { kind: "connected", read: parsed };
    }
    return { kind: "unread", error: "the Gauzy feed answered in a shape this page cannot read" };
  }
  if (isFeedOff(status, body)) return { kind: "off" };
  return { kind: "unread", error: refusalText(body, status) };
}

/** Anything a posted form can be read through: `FormData` (with script) or `URLSearchParams`. */
export type PostedForm = {
  get(name: string): unknown;
  delete(name: string): void;
};

const text = (form: PostedForm, name: string) => {
  const value = form.get(name);
  return typeof value === "string" ? value.trim() : "";
};

/** The scope a form names: the workspace id, or `""` for the signed-in seller's own feed. */
export function scopeOf(form: PostedForm): string {
  return text(form, GAUZY_FIELDS.scope);
}

/**
 * Reads the refresh token out of a posted form and DELETES it from the form.
 *
 * Called first, before anything that can await or throw. With JavaScript off, SolidStart answers a
 * form post with a redirect and a `flash` cookie holding the result AND every posted field
 * (`[...form.entries()]`, read off this very object after the action returns or throws). Taking
 * the token out of the object is what keeps it out of that cookie, and so out of the browser.
 */
export function takeToken(form: PostedForm): string {
  const token = text(form, GAUZY_FIELDS.token);
  form.delete(GAUZY_FIELDS.token);
  return token;
}

/** The server half's connect, as {@link connectFromForm} is handed it. */
export type ConnectWith = (form: PostedForm, token: string) => Promise<Outcome<GauzyConnected>>;

/**
 * The connect action's whole body: take the token out of the posted form, THEN load and run the
 * server half.
 *
 * One function, so the order cannot be rearranged inside the action: the action's body is a single
 * `return connectFromForm(form, …)`, and nothing it hands over runs before the token is taken.
 * `load` is the server half's dynamic import. If it throws — or the connect does — SolidStart's no-JS
 * answer copies the posted fields into its `flash` cookie from this same object, and by then the
 * token is no longer one of them.
 */
export async function connectFromForm(
  form: PostedForm,
  load: () => Promise<ConnectWith>,
): Promise<Outcome<GauzyConnected>> {
  const token = takeToken(form);
  const connect = await load();
  return connect(form, token);
}

/**
 * Whether a connect has answered — accepted, refused or thrown. With script on the page does not
 * reload, so this is when the token field is emptied ({@link clearToken}), whatever the answer: a
 * refused connect may have spent the token too.
 */
export function connectFinished(submission: {
  readonly result?: unknown;
  readonly error?: unknown;
}): boolean {
  return submission.result !== undefined || submission.error !== undefined;
}

/**
 * Empties the token field of the connect form and touches nothing else. Not `form.reset()`: that
 * would also put the URL, tenant and organisation back to the values the server drew, throwing
 * away what the person just typed (and, after a refusal, what they need to correct).
 */
export function clearToken(form: Pick<ParentNode, "querySelector"> | undefined): void {
  const field = form?.querySelector<HTMLInputElement>(`input[name="${GAUZY_FIELDS.token}"]`);
  if (field) field.value = "";
}

/** What `PUT …/gauzy` takes (`ConnectBody`, `deny_unknown_fields`). */
export type ConnectBody = {
  readonly api_url: string;
  readonly tenant_id: string;
  readonly organization_id: string;
  readonly default_project_id?: string;
  readonly refresh_token: string;
};

/** What `PUT …/gauzy/mappings` takes (`MappingBody`, `deny_unknown_fields`). */
export type MappingBody = {
  readonly worker_kind: string;
  readonly worker_ref: string;
  readonly employee_id: string;
  readonly project_id?: string;
};

export type Built<T> =
  | { readonly ok: true; readonly body: T }
  | { readonly ok: false; readonly error: string };

/**
 * The connect body from the form and the token already taken out of it. Only presence is checked
 * here: the URL rule, the lengths and the test call are the API's, and its sentence is shown.
 */
export function connectBody(form: PostedForm, token: string): Built<ConnectBody> {
  const api_url = text(form, GAUZY_FIELDS.apiUrl);
  const tenant_id = text(form, GAUZY_FIELDS.tenant);
  const organization_id = text(form, GAUZY_FIELDS.organization);
  if (!api_url || !tenant_id || !organization_id) {
    return { ok: false, error: "give the Gauzy API URL, the tenant id and the organisation id" };
  }
  if (!token) return { ok: false, error: "paste the connector user's refresh token" };
  const project = text(form, GAUZY_FIELDS.defaultProject);
  return {
    ok: true,
    body: {
      api_url,
      tenant_id,
      organization_id,
      ...(project ? { default_project_id: project } : {}),
      refresh_token: token,
    },
  };
}

/**
 * The mapping body from the form; a blank project falls back to the connection's default. An id
 * typed under "Or another employee id" wins over the picker's choice: it is the person saying the
 * employee is not in the list.
 */
export function mappingBody(form: PostedForm): Built<MappingBody> {
  const worker_kind = text(form, GAUZY_FIELDS.workerKind);
  const worker_ref = text(form, GAUZY_FIELDS.workerRef);
  const employee_id = text(form, GAUZY_FIELDS.employeeOther) || text(form, GAUZY_FIELDS.employee);
  if (!GAUZY_WORKER_KINDS.some((kind) => kind.token === worker_kind)) {
    return { ok: false, error: "pick an account, a team member or an agent instance" };
  }
  if (!worker_ref) return { ok: false, error: "name the worker to map" };
  if (!employee_id) return { ok: false, error: "give the Gauzy employee id" };
  const project = text(form, GAUZY_FIELDS.project);
  return {
    ok: true,
    body: { worker_kind, worker_ref, employee_id, ...(project ? { project_id: project } : {}) },
  };
}

/** What `POST …/gauzy/mappings/remove` takes (`RemoveMappingBody`, `deny_unknown_fields`). */
export type RemoveMappingBody = { readonly worker_kind: string; readonly worker_ref: string };

/** The removal body from a row's "Remove" form. */
export function removeBody(form: PostedForm): Built<RemoveMappingBody> {
  const worker_kind = text(form, GAUZY_FIELDS.workerKind);
  const worker_ref = text(form, GAUZY_FIELDS.workerRef);
  if (!GAUZY_WORKER_KINDS.some((kind) => kind.token === worker_kind)) {
    return { ok: false, error: "pick an account, a team member or an agent instance" };
  }
  if (!worker_ref) return { ok: false, error: "name the worker whose mapping goes" };
  return { ok: true, body: { worker_kind, worker_ref } };
}

/** The line under a removed mapping. */
export const UNMAPPED_LINE =
  "Mapping removed. Time already in Gauzy keeps its employee; new records for this worker wait until it is mapped again.";

/** One employee the connect test read, as the page lists it. */
export type GauzyEmployee = { readonly id: string; readonly name: string | null };

/**
 * The mapping forms' employee field: a picker over the organisation's employees
 * (`GET …/gauzy/employees`), or — only when that list could not be read — a typed id, with the
 * sentence saying why.
 */
export type GauzyEmployeeList =
  | {
      readonly kind: "listed";
      readonly employees: readonly GauzyEmployee[];
      /** Gauzy's own count, when it sent one. */
      readonly total: number | null;
      /** Whether every employee Gauzy counts is listed; an API without the field lists all. */
      readonly complete: boolean;
    }
  | { readonly kind: "typed"; readonly reason: string };

/** Why the id is typed, when the employee route itself is missing (an API that predates it). */
const NO_EMPLOYEE_ROUTE = "this deployment's API does not list Gauzy's employees";

/**
 * What `GET …/gauzy/employees` answered, as the field the forms draw. A `2xx` with at least one
 * employee is the picker; anything else is the typed id and the API's own sentence (a code-less
 * `404` is a route this API does not have yet, not the feed being off: the read already answered).
 */
export function employeesFrom(status: number, body: string): GauzyEmployeeList {
  if (status >= 200 && status < 300) {
    let parsed: unknown;
    try {
      parsed = JSON.parse(body);
    } catch {
      return {
        kind: "typed",
        reason: "the employee list came back in a shape this page cannot read",
      };
    }
    const answer = parsed as { employees?: unknown; total?: unknown; complete?: unknown } | null;
    const raw = answer?.employees;
    if (!Array.isArray(raw)) {
      return {
        kind: "typed",
        reason: "the employee list came back in a shape this page cannot read",
      };
    }
    const employees: GauzyEmployee[] = [];
    for (const entry of raw) {
      const { id, name } = (entry ?? {}) as { id?: unknown; name?: unknown };
      if (typeof id !== "string" || !id) continue;
      employees.push({ id, name: typeof name === "string" && name.trim() ? name.trim() : null });
    }
    const total = typeof answer?.total === "number" ? answer.total : null;
    return employees.length > 0
      ? { kind: "listed", employees, total, complete: answer?.complete !== false }
      : { kind: "typed", reason: "Gauzy listed no employees in this organisation" };
  }
  if (isFeedOff(status, body)) return { kind: "typed", reason: NO_EMPLOYEE_ROUTE };
  return { kind: "typed", reason: refusalText(body, status) };
}

/** The sentence above the mapping table when the id is typed. */
export function typedEmployeeLine(reason: string): string {
  return `Gauzy's employee list could not be read, so each mapping takes a typed employee id. Why: ${reason}`;
}

/**
 * The sentence above the mapping table when the list holds only some of the organisation: the
 * picker shows those, and "Or another employee id" takes anyone else.
 */
export function partialEmployeesLine(list: {
  employees: readonly unknown[];
  total: number | null;
}) {
  const counted = list.total === null ? "more employees than" : `${list.total} employees, and`;
  return `Gauzy has ${counted} the list holds the first ${list.employees.length}. For anyone not in it, type their id under "Or another employee id".`;
}

/** An employee as a picker's option names them: the name and the id, or the id alone. */
export function employeeLabel(employee: GauzyEmployee): string {
  return employee.name ? `${employee.name} · ${employee.id}` : employee.id;
}

/** A mapped employee id as the table shows it: with its name when the list has one. */
export function mappedEmployee(id: string, list: GauzyEmployeeList | undefined): string {
  const known = list?.kind === "listed" ? list.employees.find((e) => e.id === id) : undefined;
  return known ? employeeLabel(known) : id;
}

/** What the connect action carries back to the page. */
export type GauzyConnected = {
  readonly employee_count: number;
  /**
   * At most the first {@link EMPLOYEES_SHOWN}, as many as fit {@link EMPLOYEES_BUDGET}; names cut to
   * forty characters, ids to sixty-four (a cut id ends in "…", so it cannot pass for a whole one).
   */
  readonly employees: readonly GauzyEmployee[];
};

/** The first `max` characters (code points, so no emoji is split in half). */
const first = (value: string, max: number) => Array.from(value).slice(0, max).join("");

/**
 * The connect answer, cut to what the page shows.
 *
 * Bounded because the no-JavaScript path carries an action's result back in a cookie, and a cookie
 * over 4 KB is dropped by the browser: an organisation's full employee list, or one employee whose
 * id or name is far longer than Gauzy's own, would make the page that answers the form silently
 * lose its confirmation. Every field is capped, and the list stops at the byte budget. The count
 * is always whole.
 */
export function connectedSummary(answer: unknown): GauzyConnected {
  const employees = (answer as { employees?: unknown } | null)?.employees;
  const list = Array.isArray(employees) ? employees : [];
  const shown: GauzyEmployee[] = [];
  // `[` and `]`, encoded as SolidStart's cookie encodes them.
  let spent = encodeURIComponent("[]").length;
  for (const employee of list.slice(0, EMPLOYEES_SHOWN)) {
    const { id, name } = (employee ?? {}) as { id?: unknown; name?: unknown };
    const whole = typeof id === "string" ? id : "";
    const entry: GauzyEmployee = {
      id: Array.from(whole).length > EMPLOYEE_ID_MAX ? `${first(whole, EMPLOYEE_ID_MAX)}…` : whole,
      name: typeof name === "string" && name.trim() ? first(name.trim(), EMPLOYEE_NAME_MAX) : null,
    };
    // The entry and the comma before it, as they would sit in the cookie.
    const cost = encodeURIComponent(`,${JSON.stringify(entry)}`).length;
    if (spent + cost > EMPLOYEES_BUDGET) break;
    shown.push(entry);
    spent += cost;
  }
  return { employee_count: list.length, employees: shown };
}

const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;

/** The line under a successful connect. */
export function connectedLine(connected: GauzyConnected): string {
  const shown =
    connected.employee_count > connected.employees.length
      ? ` The first ${connected.employees.length} are listed here.`
      : "";
  return `Connected. Gauzy answered the test call and listed ${plural(connected.employee_count, "employee", "employees")}.${shown}`;
}

/** The line under a saved mapping. */
export function mappedLine(released: unknown): string {
  const count = typeof released === "number" ? released : 0;
  return count > 0
    ? `Mapping saved. ${plural(count, "waiting record", "waiting records")} went back to the writer.`
    : "Mapping saved.";
}

/** The line under "retry parked". */
export function retriedLine(retried: unknown): string {
  const count = typeof retried === "number" ? retried : 0;
  return count > 0
    ? `${plural(count, "record", "records")} went back to the writer.`
    : "Nothing was waiting to be retried.";
}

/** The line under a disconnect. */
export const DISCONNECTED_LINE =
  "Disconnected. New writes stop; the map and every record are kept, so reconnecting continues without duplicates.";

/** The connection's state as a label and a sentence. */
export function statusWords(status: string): { label: string; sentence: string } {
  switch (status) {
    case "active":
      return { label: "Active", sentence: "New time is written to Gauzy as it is settled." };
    case "needs_credentials":
      return {
        label: "Needs a fresh token",
        sentence:
          "Nothing is written until the connector user's refresh token is replaced. Records wait and are written after a reconnect.",
      };
    case "disabled":
      return {
        label: "Disconnected",
        sentence: "New writes are stopped. The map and every record are kept.",
      };
    default:
      return { label: status, sentence: "" };
  }
}

/** A waiting record's state, in words. */
export function recordStateLabel(state: string): string {
  switch (state) {
    case "needs_mapping":
      return "Waiting for a mapping";
    case "parked":
      return "Parked";
    case "blocked_by_existing_time":
      return "Blocked by time already in Gauzy";
    default:
      return state;
  }
}

/** A worker as the tables name it. */
export function workerLabel(kind: string, ref: string): string {
  if (kind === "account") return `@${ref}`;
  if (kind === "member") return `${ref} (team member)`;
  if (kind === "instance") return `${ref} (agent instance)`;
  return ref;
}

/** The backlog in one sentence. */
export function backlogLine(read: Pick<GauzyRead, "backlog" | "held_for_refusal_window">): string {
  const waiting = `${plural(read.backlog, "record", "records")} waiting to be written`;
  return read.held_for_refusal_window > 0
    ? `${waiting}, ${read.held_for_refusal_window} of them held until the buyer's refusal window closes`
    : waiting;
}

/**
 * How the waiting list is ordered, and whether it is all of it: the read lists one page of at most
 * fifty records, oldest first, while the counts above it are whole. The first page names itself the
 * oldest; a later one says how many of the total it shows.
 */
export function waitingListLine(
  read: Pick<
    GauzyRead,
    "needs_mapping" | "parked" | "blocked_by_existing_time" | "attention" | "attention_page"
  >,
): string {
  const total = read.needs_mapping + read.parked + read.blocked_by_existing_time;
  if (read.attention_page?.previous) {
    return `${read.attention.length} of ${total}, oldest first, continuing from the previous page.`;
  }
  return total > read.attention.length
    ? `The ${read.attention.length} oldest of ${total}, oldest first.`
    : "Oldest first.";
}

/** The console's own query parameters for a page of the waiting list. */
export const GAUZY_PAGE = { after: "gauzy_after", before: "gauzy_before" } as const;

/** Which page of the waiting list a console URL asks for; at most one of the two. */
export type WaitingPage = {
  readonly after?: string | undefined;
  readonly before?: string | undefined;
};

const one = (value: unknown): string | undefined => {
  const first = Array.isArray(value) ? value[0] : value;
  return typeof first === "string" && first ? first : undefined;
};

/**
 * The page a console URL's query names. Both at once is no link the console draws, so it is read
 * as neither (the first page), rather than sent on for the API to refuse.
 */
export function waitingPageOf(query: Record<string, unknown>): WaitingPage {
  const after = one(query[GAUZY_PAGE.after]);
  const before = one(query[GAUZY_PAGE.before]);
  if (after && before) return {};
  if (after) return { after };
  if (before) return { before };
  return {};
}

/** The query the read sends the API for `page` (`?attention_after=` / `?attention_before=`). */
export function waitingQuery(page: WaitingPage): string {
  if (page.after) return `?${new URLSearchParams({ attention_after: page.after })}`;
  if (page.before) return `?${new URLSearchParams({ attention_before: page.before })}`;
  return "";
}

/**
 * The console URL of another page of the waiting list: this page's own path and query, with the
 * Gauzy cursor replaced and everything else (the workspace, the account filters) kept, landing on
 * the panel. A plain link, so it pages with JavaScript off.
 */
export function waitingPageHref(pathname: string, search: string, page: WaitingPage): string {
  const params = new URLSearchParams(search);
  params.delete(GAUZY_PAGE.after);
  params.delete(GAUZY_PAGE.before);
  if (page.after) params.set(GAUZY_PAGE.after, page.after);
  else if (page.before) params.set(GAUZY_PAGE.before, page.before);
  const query = params.toString();
  return `${pathname}${query ? `?${query}` : ""}#gauzy`;
}

/** One row of the mapping table. */
export type MappingRow = {
  readonly kind: string;
  readonly ref: string;
  readonly employee_id: string | null;
  readonly project_id: string | null;
  /** How many of its records wait in `needs_mapping` among the ones the read listed. */
  readonly waiting: number;
};

/**
 * The rows the mapping table lists: every worker the page knows (the workspace's accounts, or the
 * seller), then every mapped worker beyond those, then every worker a waiting record names that
 * nothing maps yet (a team member or an instance a usage report named). One row per worker.
 */
export function mappingRows(
  workers: readonly { kind: string; ref: string }[],
  mappings: readonly GauzyMapping[],
  attention: readonly GauzyAttention[],
): MappingRow[] {
  const rows = new Map<string, MappingRow>();
  const key = (kind: string, ref: string) => `${kind}\u0000${ref}`;
  const waiting = (kind: string, ref: string) =>
    attention.filter(
      (record) =>
        record.state === "needs_mapping" &&
        record.worker_kind === kind &&
        record.worker_ref === ref,
    ).length;
  const add = (kind: string, ref: string) => {
    if (!ref || rows.has(key(kind, ref))) return;
    const mapped = mappings.find((m) => m.worker_kind === kind && m.worker_ref === ref);
    rows.set(key(kind, ref), {
      kind,
      ref,
      employee_id: mapped?.employee_id ?? null,
      project_id: mapped?.project_id ?? null,
      waiting: waiting(kind, ref),
    });
  };
  for (const worker of workers) add(worker.kind, worker.ref);
  for (const mapping of mappings) add(mapping.worker_kind, mapping.worker_ref);
  for (const record of attention) {
    if (record.state === "needs_mapping") add(record.worker_kind, record.worker_ref);
  }
  return [...rows.values()];
}

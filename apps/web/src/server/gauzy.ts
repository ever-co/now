// SPDX-License-Identifier: Apache-2.0
/**
 * The Gauzy time feed's server half: `/v1/seller-workspace/gauzy` for a workspace's feed and
 * `/v1/my/gauzy` for a seller with no workspace (spec 041 FR-003, FR-014).
 *
 * # One caller, the person
 *
 * Exactly as `~/server/workspace`: the session cookie travels as `x-ever-now-session`, a workspace's
 * feed names the workspace in `ever-now-workspace`, and nothing here decides who may do what. The API
 * lets owners and admins write and members read, refuses every credential and API key
 * (`console_only`), and its sentence is passed through as it was written.
 *
 * # The refresh token
 *
 * `connectGauzy` receives it already taken out of the posted form (`takeToken`, called first in
 * the action), puts it in the one request body that needs it, and drops it. It is not returned,
 * logged, cached or put in any error: the API answers the connection without it, and the answer
 * this module hands back to the page is cut down to the employee count and a few names.
 */

import { getCookie } from "@solidjs/start/http";

import {
  connectBody,
  connectedSummary,
  employeesFrom,
  feedFrom,
  type GauzyConnected,
  type GauzyEmployeeList,
  type GauzyFeed,
  mappingBody,
  type PostedForm,
  refusalOf,
  removeBody,
  scopeOf,
  type WaitingPage,
  waitingQuery,
} from "~/dashboard/gauzy";
import type { Outcome } from "./workspace";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** Said when the API does not answer at all — never the error object, which could quote a body. */
const UNREACHABLE = "Ever Now could not reach its API just now. Try again in a moment.";

/**
 * How long the page waits for the employee list. It is read through Gauzy (a refresh exchange and a
 * listing, each with the connector's own 20-second ceiling), and the whole console waits for it; past
 * this the mapping forms take a typed id and say why, rather than hold the page. Giving up here
 * cancels nothing in the API: its read runs to the end on its own, so a token Gauzy rotated is
 * sealed whether or not this page is still waiting.
 */
const EMPLOYEES_WAIT_MS = 8_000;

/** Said when the employee list took longer than {@link EMPLOYEES_WAIT_MS}. */
const EMPLOYEES_SLOW =
  "Gauzy took too long to list the organisation's employees. Reload to try again";

function sessionToken(): string | undefined {
  return getCookie("ever_now_session") || undefined;
}

/** The route family: a workspace's feed, or the signed-in seller's own. */
function base(workspace: string): string {
  return workspace ? "/v1/seller-workspace/gauzy" : "/v1/my/gauzy";
}

type Answer = { readonly status: number; readonly text: string };

/** One call as the person: the answer, or the sentence for why there is none. */
async function ask(
  path: string,
  workspace: string,
  method: "GET" | "POST" | "PUT",
  body?: unknown,
  wait?: { readonly ms: number; readonly said: string },
): Promise<Answer | string> {
  const token = sessionToken();
  if (!token) return "your session has ended: sign in again";
  const headers: Record<string, string> = {
    accept: "application/json",
    "x-ever-now-session": token,
  };
  if (workspace) headers["ever-now-workspace"] = workspace;
  const init: RequestInit = { method, headers };
  if (body !== undefined) {
    headers["content-type"] = "application/json";
    init.body = JSON.stringify(body);
  }
  if (wait) init.signal = AbortSignal.timeout(wait.ms);
  try {
    const response = await fetch(`${API}${path}`, init);
    return { status: response.status, text: await response.text() };
  } catch (error) {
    // `AbortSignal.timeout` rejects with a `DOMException` named `TimeoutError`; only its name is
    // read, never its message.
    if (wait && (error as { name?: unknown } | null)?.name === "TimeoutError") return wait.said;
    return UNREACHABLE;
  }
}

/** A write's outcome: the parsed answer, or the refusal in the API's words. */
async function write(
  path: string,
  workspace: string,
  method: "POST" | "PUT",
  body?: unknown,
): Promise<Outcome<unknown>> {
  const answer = await ask(path, workspace, method, body);
  if (typeof answer === "string") return { ok: false, error: answer };
  if (answer.status < 200 || answer.status >= 300) {
    return { ok: false, error: refusalOf(answer.status, answer.text) };
  }
  // An unreadable success body is still a success: the write happened.
  try {
    return { ok: true, value: answer.text ? (JSON.parse(answer.text) as unknown) : null };
  } catch {
    return { ok: true, value: null };
  }
}

/**
 * The feed of a workspace (its id) or of the signed-in seller (`""`), as the panel's states, with
 * `page` of the waiting list. A connected feed carries the employee list its mapping forms pick
 * from, or why they take a typed id.
 */
export async function gauzyFeed(workspace: string, page: WaitingPage = {}): Promise<GauzyFeed> {
  const answer = await ask(`${base(workspace)}${waitingQuery(page)}`, workspace, "GET");
  if (typeof answer === "string") return { kind: "unread", error: answer };
  const feed = feedFrom(answer.status, answer.text);
  // Only a reader who may change the feed draws the forms the list is for; for anyone else the
  // call would be refused, or spend the connector user's token for nothing.
  if (feed.kind !== "connected" || feed.read.can_write !== true) return feed;
  return { ...feed, employees: await gauzyEmployees(workspace) };
}

/**
 * GET `…/gauzy/employees` — the organisation's employees, read by the API through the stored
 * connection. Owners and admins only (a member's call is refused, and a member draws no form that
 * would use it).
 */
export async function gauzyEmployees(workspace: string): Promise<GauzyEmployeeList> {
  const answer = await ask(`${base(workspace)}/employees`, workspace, "GET", undefined, {
    ms: EMPLOYEES_WAIT_MS,
    said: EMPLOYEES_SLOW,
  });
  if (typeof answer === "string") return { kind: "typed", reason: answer };
  return employeesFrom(answer.status, answer.text);
}

/**
 * PUT `…/gauzy` — connect, or reconnect, after the API's test call. `token` was taken out of
 * `form` before this ran; the form names the scope and the four other fields.
 */
export async function connectGauzy(
  form: PostedForm,
  token: string,
): Promise<Outcome<GauzyConnected>> {
  const built = connectBody(form, token);
  if (!built.ok) return built;
  const workspace = scopeOf(form);
  const answered = await write(base(workspace), workspace, "PUT", built.body);
  if (!answered.ok) return answered;
  return { ok: true, value: connectedSummary(answered.value) };
}

/** PUT `…/gauzy/mappings` — one worker's time goes to a Gauzy employee. */
export async function mapGauzyWorker(form: PostedForm): Promise<Outcome<{ released: number }>> {
  const built = mappingBody(form);
  if (!built.ok) return built;
  const workspace = scopeOf(form);
  const answered = await write(`${base(workspace)}/mappings`, workspace, "PUT", built.body);
  if (!answered.ok) return answered;
  const released = (answered.value as { released?: unknown } | null)?.released;
  return { ok: true, value: { released: typeof released === "number" ? released : 0 } };
}

/**
 * POST `…/gauzy/mappings/remove` — one worker's time stops going to its Gauzy employee.
 *
 * The mapping already being gone (`404 gauzy_unknown_mapping`) is the removal having happened: a
 * form posted twice with script off, or a second tab, asked for the same end state and got it.
 */
export async function removeGauzyMapping(form: PostedForm): Promise<Outcome<{ removed: true }>> {
  const built = removeBody(form);
  if (!built.ok) return built;
  const workspace = scopeOf(form);
  const answer = await ask(`${base(workspace)}/mappings/remove`, workspace, "POST", built.body);
  if (typeof answer === "string") return { ok: false, error: answer };
  if ((answer.status >= 200 && answer.status < 300) || alreadyRemoved(answer)) {
    return { ok: true, value: { removed: true } };
  }
  return { ok: false, error: refusalOf(answer.status, answer.text) };
}

/** Whether a refused removal is the API saying there is no such mapping (any more). */
function alreadyRemoved(answer: Answer): boolean {
  if (answer.status !== 404) return false;
  try {
    return (JSON.parse(answer.text) as { code?: unknown } | null)?.code === "gauzy_unknown_mapping";
  } catch {
    return answer.text.startsWith("gauzy_unknown_mapping:");
  }
}

/** POST `…/gauzy/retry` — parked and blocked records go back to the writer. */
export async function retryGauzy(form: PostedForm): Promise<Outcome<{ retried: number }>> {
  const workspace = scopeOf(form);
  const answered = await write(`${base(workspace)}/retry`, workspace, "POST");
  if (!answered.ok) return answered;
  const retried = (answered.value as { retried?: unknown } | null)?.retried;
  return { ok: true, value: { retried: typeof retried === "number" ? retried : 0 } };
}

/** POST `…/gauzy/disconnect` — new writes stop; the map and records stay. */
export async function disconnectGauzy(form: PostedForm): Promise<Outcome<{ disconnected: true }>> {
  const workspace = scopeOf(form);
  const answered = await write(`${base(workspace)}/disconnect`, workspace, "POST");
  if (!answered.ok) return answered;
  return { ok: true, value: { disconnected: true } };
}

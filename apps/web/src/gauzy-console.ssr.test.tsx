// SPDX-License-Identifier: Apache-2.0
/**
 * The Gauzy time feed in the console, as the server sends it to a browser with JavaScript off
 * (spec 041 FR-014, FR-003).
 *
 * The REAL routes — `/dashboard/workspace` and `/dashboard/settings` — are rendered through
 * `renderToStringAsync`, with their real server modules (`~/server/gauzy`, `~/server/workspace`,
 * `~/server/my`, `~/server/session`). Only the network is faked: `fetch` answers as the Rust API
 * does, in the shapes `crates/api/src/gauzy.rs` writes, and records every request, so the forms
 * the page draws can be posted through the same server functions the actions call and the body
 * that reaches the API checked against the API's `deny_unknown_fields` structs.
 *
 * Held here, each with its control:
 *
 *  - an owner gets the forms; a member reads the same feed with none (the API refuses a member's
 *    write on its own; the page draws no control it would refuse);
 *  - a deployment without the plugin gets one sentence, a `200` page and no form — never an error;
 *  - every value from the API is escaped (Gauzy's messages, worker refs, employee names);
 *  - the refresh token reaches the API once and appears in nothing after: not in the action's
 *    result, not in what SolidStart's no-JS answer copies into its `flash` cookie, not in the page
 *    that answers the connect (hydration payload included), not in any console line;
 *  - (N-11c) the mapping forms pick from the organisation's employees and fall back to a typed id,
 *    with the reason, only when that list fails; a mapped row carries "Remove"; and the waiting
 *    list pages with plain links.
 */

import { readFileSync } from "node:fs";
import path from "node:path";

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { Window } from "happy-dom";
import { type Component, Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { SESSION } = vi.hoisted(() => ({ SESSION: "sess-gauzy-console" }));

// `@solidjs/start/http` pulls `server-only`, which this workspace does not install (see
// `meta-coverage.ssr.test.tsx`). The session cookie is the one thing read from it here.
vi.mock("@solidjs/start/http", () => ({
  getCookie: (name: string) => (name === "ever_now_session" ? SESSION : undefined),
  setCookie: () => {},
  deleteCookie: () => {},
  setHeader: () => {},
  getRequestEvent: () => undefined,
}));

import {
  type ConnectWith,
  connectFromForm,
  GAUZY_OFF,
  type PostedForm,
  takeToken,
} from "./dashboard/gauzy";
import { gauzyConnectAction } from "./dashboard/gauzy-panel";
import SettingsPage from "./routes/dashboard/settings";
import WorkspacePage from "./routes/dashboard/workspace";
import {
  connectGauzy,
  disconnectGauzy,
  mapGauzyWorker,
  removeGauzyMapping,
  retryGauzy,
} from "./server/gauzy";

/** A refresh token distinctive enough that finding it anywhere is never a coincidence. */
const TOKEN = "rt-7Qx91fGauzyRefresh-DO-NOT-RENDER-3e8b";

/** The router's own 404, as the problem layer wraps it: what every Gauzy path answers when off. */
const ROUTER_404 = {
  type: "about:blank",
  title: "Not Found",
  status: 404,
  "x-ever-now-problem-types": false,
  detail: "not found",
};

const CONNECTION = {
  id: "01JGAUZYCONNECTION0000000",
  api_url: "https://api.gauzy.example",
  tenant_id: "tenant-1",
  organization_id: "org-1",
  default_project_id: "project-default",
  status: "active",
  status_reason: null as string | null,
  status_since: "2026-11-01T09:00:00Z",
  last_write_at: "2026-11-01T10:15:00Z" as string | null,
  credential: "stored encrypted; never returned",
};

/** A connected feed with one record in each waiting state, as `summary_json` writes it. */
function connectedRead(
  over: Partial<typeof CONNECTION> = {},
  reason = "no Gauzy employee is mapped",
) {
  return {
    connection: { ...CONNECTION, ...over },
    backlog: 4,
    held_for_refusal_window: 1,
    written: 9,
    corrected_to_zero: 1,
    needs_mapping: 1,
    parked: 1,
    blocked_by_existing_time: 1,
    attention: [
      {
        record_key: "ever-now:ws-1:slot-1:2026-11-01:account:atlas",
        state: "needs_mapping",
        worker_kind: "account",
        worker_ref: "atlas",
        billing_day: "2026-11-01",
        minutes: 60,
        reason,
      },
      {
        record_key: "ever-now:ws-1:slot-2:2026-11-01:member:ada",
        state: "parked",
        worker_kind: "member",
        worker_ref: "ada",
        billing_day: "2026-11-01",
        minutes: 45,
        reason: "Gauzy refused the time log (400): Project not found",
      },
      {
        record_key: "ever-now:ws-1:slot-3:2026-11-02:instance:i-7",
        state: "blocked_by_existing_time",
        worker_kind: "instance",
        worker_ref: "i-7",
        billing_day: "2026-11-02",
        minutes: 30,
        reason: "the employee already has time in Gauzy over this window",
      },
    ],
    mappings: [
      { worker_kind: "member", worker_ref: "ada", employee_id: "emp-ada", project_id: null },
    ],
  };
}

type Recorded = {
  readonly method: string;
  readonly path: string;
  /** The query string, `?…` or `""`. */
  readonly search: string;
  /** Whether the request carried an abort signal (a deadline). */
  readonly signal: boolean;
  readonly headers: Record<string, string>;
  readonly body: string | null;
};

let requests: Recorded[] = [];
let role = "owner";
let gauzyRead: { status: number; body: unknown } = { status: 200, body: { connection: null } };
/** A write's answer, by `METHOD path`; a write with none answers the router's 404. */
let writes: Record<string, { status: number; body: unknown }> = {};
/** What `GET …/gauzy/employees` answers; by default the router's 404 (an API without the route). */
let employeesAnswer: { status: number; body: unknown } | "timeout" = {
  status: 404,
  body: ROUTER_404,
};

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), {
    status,
    headers: {
      "content-type": status >= 400 ? "application/problem+json" : "application/json",
    },
  });

/** The Rust API, as far as these two pages ask it anything. */
async function fakeApi(input: RequestInfo | URL, init?: RequestInit): Promise<Response> {
  const url = new URL(String(input));
  const method = init?.method ?? "GET";
  requests.push({
    method,
    path: url.pathname,
    search: url.search,
    signal: Boolean(init?.signal),
    headers: Object.fromEntries(new Headers(init?.headers).entries()),
    body: typeof init?.body === "string" ? init.body : null,
  });
  const path = url.pathname;
  if (method === "GET") {
    if (path === "/v1/me")
      return json(200, { id: "acc-1", email: "o@example.com", handle: "atlas" });
    if (path === "/v1/seller-workspace/gauzy/employees" || path === "/v1/my/gauzy/employees") {
      // What `AbortSignal.timeout` rejects with once the deadline passes.
      if (employeesAnswer === "timeout") {
        throw Object.assign(new Error("The operation was aborted due to timeout"), {
          name: "TimeoutError",
        });
      }
      return json(employeesAnswer.status, employeesAnswer.body);
    }
    if (path === "/v1/my/workspaces") {
      return json(200, {
        workspaces: [{ id: "ws-1", name: "Atlas Works", role }],
        invitations: [],
      });
    }
    if (path === "/v1/seller-workspace") {
      return json(200, {
        workspace: { id: "ws-1", name: "Atlas Works", platform_entity: "us", suspended: false },
        accounts: 1,
        limits: { accounts: 50 },
        payees: [],
        caller: { kind: "session", role },
      });
    }
    if (path === "/v1/seller-workspace/accounts") {
      return json(200, {
        accounts: [
          {
            id: "acc-atlas",
            handle: "atlas",
            kind: "agent",
            paused: false,
            deactivated: false,
            suspended: false,
            payee: null,
            listing_version: null,
          },
        ],
      });
    }
    if (path === "/v1/seller-workspace/gauzy" || path === "/v1/my/gauzy") {
      // A connected read says whether this reader may change the feed: an owner or admin of the
      // workspace, or the seller on its own feed.
      const body = gauzyRead.body as { connection?: unknown } | null;
      if (gauzyRead.status === 200 && body?.connection) {
        const canWrite = path === "/v1/my/gauzy" || role === "owner" || role === "admin";
        return json(200, { can_write: canWrite, ...body });
      }
      return json(gauzyRead.status, gauzyRead.body);
    }
    if (path === "/v1/my/settings") {
      return json(200, {
        handle: "atlas",
        kind: "agent",
        sale_state: "unlisted",
        sale_state_note: "Nothing is listed yet.",
        minimum_sale_minor: 500,
        currency: "USD",
        fields: [],
      });
    }
    return json(404, ROUTER_404);
  }
  const answer = writes[`${method} ${path}`];
  return answer ? json(answer.status, answer.body) : json(404, ROUTER_404);
}

beforeEach(() => {
  requests = [];
  role = "owner";
  gauzyRead = { status: 200, body: { connection: null } };
  writes = {};
  employeesAnswer = { status: 404, body: ROUTER_404 };
  vi.stubGlobal("fetch", fakeApi);
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

/** The flash submission SolidStart's server builds from its cookie (`initFromFlash`). */
type Flash = { input: unknown[]; url: string; pending: false; result: unknown };

/** A page as the server sends it, after every read it makes has resolved. */
async function render(
  path: string,
  pattern: string,
  Page: Component,
  flash?: Flash,
): Promise<{ html: string; status: number }> {
  const event = {
    request: new Request(`http://ever.test${path}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
    ...(flash ? { router: { submission: flash } } : {}),
  } as unknown as RequestEvent;
  const html = await provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <MetaProvider>
        <Suspense>
          <Router url={path}>
            <Route path={pattern} component={Page} />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
  return { html, status: (event as unknown as { response: { status: number } }).response.status };
}

const workspacePage = (flash?: Flash) =>
  render("/dashboard/workspace?w=ws-1", "/dashboard/workspace", WorkspacePage, flash);
const settingsPage = (flash?: Flash) =>
  render("/dashboard/settings", "/dashboard/settings", SettingsPage, flash);

/** One section of the page, parsed. */
function section(html: string, testid: string): Element {
  const window = new Window();
  window.document.body.innerHTML = html;
  const found = window.document.querySelector(`[data-testid="${testid}"]`);
  if (!found) throw new Error(`no [data-testid="${testid}"] on the page`);
  return found as unknown as Element;
}

/** The visible text: markup, hydration payload and markers removed, entities decoded. */
function textOf(node: Element | string): string {
  const markup = typeof node === "string" ? node : node.outerHTML;
  return markup
    .replace(/<script[\s\S]*?<\/script>/g, " ")
    .replace(/<!--[\s\S]*?-->/g, "")
    .replace(/<[^>]+>/g, " ")
    .replace(/&lt;/g, "<")
    .replace(/&gt;/g, ">")
    .replace(/&quot;/g, '"')
    .replace(/&#39;/g, "'")
    .replace(/&amp;/g, "&")
    .replace(/\s+/g, " ")
    .trim();
}

/**
 * What a browser with JavaScript off posts for this form: every named field at the value the
 * page drew (a select at its selected option), with `fill` standing in for what a person typed.
 * `application/x-www-form-urlencoded`, which SolidStart hands the action as `URLSearchParams`.
 */
function posted(form: Element, fill: Record<string, string> = {}): URLSearchParams {
  expect(form.getAttribute("method")).toBe("post");
  const body = new URLSearchParams();
  for (const field of form.querySelectorAll("input[name], select[name]")) {
    const name = field.getAttribute("name") ?? "";
    const drawn =
      field.tagName === "SELECT"
        ? ((field.querySelector("option[selected]") ?? field.querySelector("option"))?.getAttribute(
            "value",
          ) ?? "")
        : (field.getAttribute("value") ?? "");
    body.append(name, fill[name] ?? drawn);
  }
  return body;
}

/** The action's loader, with the real server half (only `fetch` is faked). */
const serverHalf = async (): Promise<ConnectWith> => connectGauzy;

/**
 * The `flash` cookie SolidStart's no-JS answer writes, built as `handleNoJS` in `@solidjs/start`
 * 2.0.4 (`dist/fns/handler.js`) builds it: the result (an error's message when one was thrown) and
 * every field of the posted object the action received.
 */
function noJsFlash(result: unknown, body: URLSearchParams, thrown = false): string {
  const isError = result instanceof Error;
  return encodeURIComponent(
    JSON.stringify({
      url: "/_server",
      result: isError ? result.message : result,
      thrown,
      error: isError,
      input: [[...body.entries()]],
    }),
  );
}

/** `gauzyConnectAction`'s body in a source file: between its `{` and `}, "gauzy-connect");`. */
function actionBody(source: string): string | null {
  const shape =
    /export const gauzyConnectAction = action\(async \(form: FormData\) => \{([\s\S]*?)\n\}, "gauzy-connect"\);/;
  return shape.exec(source)?.[1] ?? null;
}

/** A body's statements: line comments dropped, split on `;`, whitespace folded. */
function statements(body: string): string[] {
  return body
    .split("\n")
    .filter((line) => !/^\s*\/\//.test(line))
    .join(" ")
    .split(";")
    .map((statement) => statement.replace(/\s+/g, " ").trim())
    .filter(Boolean);
}

const sent = (method: string, path: string) =>
  requests.filter((request) => request.method === method && request.path === path);

describe("the workspace console's Gauzy feed, JavaScript off", () => {
  it("an owner sees the state, the waiting records with their reasons, and every control", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    const { html } = await workspacePage();
    const feed = section(html, "workspace-gauzy");
    const text = textOf(feed);

    expect(feed.getAttribute("data-gauzy-state")).toBe("active");
    expect(text).toContain("Active. New time is written to Gauzy as it is settled.");
    expect(text).toContain("2026-11-01 10:15 UTC");
    expect(text).toContain(
      "4 records waiting to be written, 1 of them held until the buyer's refusal window closes",
    );
    expect(text).toContain("1 for a mapping · 1 parked · 1 blocked by time already in Gauzy");
    // The three waiting records, each with its state and its reason.
    expect(feed.querySelectorAll("[data-gauzy-attention]")).toHaveLength(3);
    expect(text).toContain(
      "Waiting for a mapping @atlas 2026-11-01 60 no Gauzy employee is mapped",
    );
    expect(text).toContain(
      "Parked ada (team member) 2026-11-01 45 Gauzy refused the time log (400): Project not found",
    );
    expect(text).toContain("Blocked by time already in Gauzy i-7 (agent instance)");

    // The controls: connect (as "Reconnect"), a mapping form per row, map another, retry, disconnect.
    expect(feed.querySelector("form[data-gauzy-connect]")).not.toBeNull();
    expect(text).toContain("Reconnect Gauzy");
    const rows = [...feed.querySelectorAll("[data-gauzy-mapping-row]")].map((row) =>
      row.getAttribute("data-gauzy-mapping-row"),
    );
    // The workspace's account, the mapped member, and the instance no mapping names yet is NOT
    // listed (its record is blocked, not waiting for a mapping).
    expect(rows).toEqual(["account:atlas", "member:ada"]);
    expect(feed.querySelectorAll("form[data-gauzy-map]")).toHaveLength(2);
    expect(feed.querySelector("form[data-gauzy-map-other]")).not.toBeNull();
    expect(feed.querySelector("form[data-gauzy-retry]")).not.toBeNull();
    expect(feed.querySelector("form[data-gauzy-disconnect]")).not.toBeNull();
    expect(feed.querySelector("[data-gauzy-readonly]")).toBeNull();
  });

  it("the connect form asks for the token in a password field that is never filled, and says it is spent", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    const form = feed.querySelector("form[data-gauzy-connect]") as Element;
    const token = form.querySelector('input[name="refresh_token"]') as Element;
    expect(token.getAttribute("type")).toBe("password");
    // `new-password`: Chrome ignores `off` on a password field and offers to save it.
    expect(token.getAttribute("autocomplete")).toBe("new-password");
    for (const ignore of ["data-1p-ignore", "data-lpignore", "data-bwignore"]) {
      expect(token.hasAttribute(ignore), ignore).toBe(true);
    }
    expect(token.getAttribute("data-lpignore")).toBe("true");
    // Control: the opt-out is the token's alone; the URL is an ordinary field.
    const url = form.querySelector('input[name="api_url"]') as Element;
    expect(url.hasAttribute("data-1p-ignore")).toBe(false);
    expect(url.getAttribute("autocomplete")).toBeNull();
    expect(token.hasAttribute("value")).toBe(false);
    expect(form.getAttribute("method")).toBe("post");
    expect(textOf(form)).toContain("the one you paste is spent by the test");
    // Control: the other fields ARE drawn with the stored connection's values, for a reconnect.
    expect(form.querySelector('input[name="api_url"]')?.getAttribute("value")).toBe(
      "https://api.gauzy.example",
    );
  });

  it("a member reads the same feed with no control at all", async () => {
    role = "member";
    gauzyRead = { status: 200, body: connectedRead() };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(feed.querySelectorAll("form")).toHaveLength(0);
    expect(feed.querySelectorAll("input, select, button")).toHaveLength(0);
    expect(textOf(feed)).toContain(
      "You can read this feed. The workspace's owners and admins connect Gauzy, map workers to employees and retry parked records.",
    );
    // Control: the read itself rendered — state, reasons and the mapping table are all there.
    expect(feed.querySelectorAll("[data-gauzy-attention]")).toHaveLength(3);
    expect(textOf(feed)).toContain("Gauzy refused the time log (400): Project not found");
    expect(feed.querySelectorAll("[data-gauzy-mapping-row]")).toHaveLength(2);
  });

  it("an admin acts like an owner (control for the member case)", async () => {
    role = "admin";
    gauzyRead = { status: 200, body: connectedRead() };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(feed.querySelector("form[data-gauzy-connect]")).not.toBeNull();
    expect(feed.querySelector("[data-gauzy-readonly]")).toBeNull();
  });

  it("without the plugin, the feed is one sentence on a 200 page, with no form and no error", async () => {
    gauzyRead = { status: 404, body: ROUTER_404 };
    const { html, status } = await workspacePage();
    const feed = section(html, "workspace-gauzy");
    expect(status).toBe(200);
    expect(feed.getAttribute("data-gauzy-state")).toBe("off");
    expect(textOf(feed)).toBe(`Gauzy time feed ${GAUZY_OFF}`);
    expect(feed.querySelectorAll("form, [role=alert]")).toHaveLength(0);
    // Control: the rest of the console rendered around it.
    expect(section(html, "workspace-overview")).toBeTruthy();
  });

  it("control: on, with nothing connected, the owner gets the connect form and no mapping table", async () => {
    gauzyRead = { status: 200, body: { connection: null } };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(feed.getAttribute("data-gauzy-state")).toBe("none");
    expect(feed.querySelector("form[data-gauzy-connect]")).not.toBeNull();
    expect(textOf(feed)).toContain("Connect Gauzy");
    expect(feed.querySelector("[data-gauzy-mappings]")).toBeNull();
    expect(feed.querySelector("form[data-gauzy-disconnect]")).toBeNull();
    // A member of a feed with nothing connected is told so.
    role = "member";
    const read = section((await workspacePage()).html, "workspace-gauzy");
    expect(textOf(read)).toContain("Gauzy is not connected yet.");
    expect(read.querySelectorAll("form")).toHaveLength(0);
  });

  it("a refused read is printed in the API's words, not as the feed being off", async () => {
    gauzyRead = {
      status: 403,
      body: {
        detail: "workspace_suspended: this workspace is suspended",
        code: "workspace_suspended",
        status: 403,
      },
    };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(feed.getAttribute("data-gauzy-state")).toBe("unread");
    expect(textOf(feed)).toContain("The Gauzy feed could not be read: this workspace is suspended");
    expect(textOf(feed)).not.toContain(GAUZY_OFF);
  });

  it("escapes every value from the API: Gauzy's messages, worker refs, the state's reason", async () => {
    const hostile = "<img src=x onerror=alert(1)>";
    gauzyRead = {
      status: 200,
      body: {
        ...connectedRead(
          { status: "needs_credentials", status_reason: "<script>alert(2)</script>" },
          hostile,
        ),
        mappings: [
          {
            worker_kind: "member",
            worker_ref: "<b>ada</b>",
            employee_id: '"><svg onload=alert(3)>',
            project_id: null,
          },
        ],
      },
    };
    const { html } = await workspacePage();
    const feed = section(html, "workspace-gauzy");
    // No value became markup: none of the elements the API's strings spell exists, and no element
    // carries an event handler.
    expect(feed.querySelectorAll("img, script, b, svg")).toHaveLength(0);
    for (const element of feed.querySelectorAll("*")) {
      for (const name of element.getAttributeNames()) expect(name).not.toMatch(/^on/);
    }
    // In text, `<` is escaped — as `&lt;` on the page and as `\x3C` in the hydration payload.
    for (const raw of [hostile, "<script>alert(2)"]) expect(html, raw).not.toContain(raw);
    expect(html).toContain("&lt;img src=x onerror=alert(1)>");
    // In an attribute, the quote is escaped, so the value is the attribute's value, whole: a `<`
    // inside a quoted attribute is text, and HTML needs no more than that.
    const row = feed.querySelector('[data-gauzy-mapping-row="member:<b>ada</b>"]');
    expect(row?.querySelector('input[name="employee_id"]')?.getAttribute("value")).toBe(
      '"><svg onload=alert(3)>',
    );
    expect(html).toContain('value="&quot;><svg onload=alert(3)>"');
    // Control: each value IS on the page, as text.
    const text = textOf(feed);
    expect(text).toContain(hostile);
    expect(text).toContain("<script>alert(2)</script>");
    expect(text).toContain("<b>ada</b> (team member)");
    expect(text).toContain("Needs a fresh token");
  });
});

describe("the seller's own Gauzy feed in settings, JavaScript off", () => {
  it("the seller gets the forms on its own feed, its handle first in the mapping table", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    const { html } = await settingsPage();
    const feed = section(html, "settings-gauzy");
    expect(feed.getAttribute("data-gauzy-state")).toBe("active");
    expect(feed.querySelector("form[data-gauzy-connect]")).not.toBeNull();
    expect(
      feed.querySelector("[data-gauzy-mapping-row]")?.getAttribute("data-gauzy-mapping-row"),
    ).toBe("account:atlas");
    expect(textOf(feed)).toContain("becomes one time log in your Gauzy");
    // The seller's own feed is read from `/v1/my/gauzy`, never with a workspace named.
    const read = sent("GET", "/v1/my/gauzy");
    expect(read).toHaveLength(1);
    expect(read[0]?.headers["ever-now-workspace"]).toBeUndefined();
    expect(read[0]?.headers["x-ever-now-session"]).toBe(SESSION);
  });

  it("without the plugin, settings carry the one sentence and no form", async () => {
    gauzyRead = { status: 404, body: ROUTER_404 };
    const { html, status } = await settingsPage();
    const feed = section(html, "settings-gauzy");
    expect(status).toBe(200);
    expect(textOf(feed)).toBe(`Gauzy time feed ${GAUZY_OFF}`);
    expect(feed.querySelectorAll("form, [role=alert]")).toHaveLength(0);
    // Control: the settings themselves rendered.
    expect(textOf(html)).toContain("Nothing is listed yet.");
  });
});

describe("the forms' request shapes against the API", () => {
  it("a row's mapping form posts the API's mapping body to the workspace's route", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    writes["PUT /v1/seller-workspace/gauzy/mappings"] = {
      status: 200,
      body: { mapping: {}, released: 2 },
    };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    const row = feed.querySelector('[data-gauzy-mapping-row="account:atlas"] form') as Element;
    const result = await mapGauzyWorker(posted(row, { employee_id: "emp-atlas" }));
    expect(result).toEqual({ ok: true, value: { released: 2 } });
    const [put] = sent("PUT", "/v1/seller-workspace/gauzy/mappings");
    expect(JSON.parse(put?.body ?? "")).toEqual({
      worker_kind: "account",
      worker_ref: "atlas",
      employee_id: "emp-atlas",
    });
    expect(put?.headers["ever-now-workspace"]).toBe("ws-1");
    expect(put?.headers["x-ever-now-session"]).toBe(SESSION);
    expect(put?.headers["content-type"]).toBe("application/json");
  });

  it("'map another worker' posts a member with its project", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    writes["PUT /v1/seller-workspace/gauzy/mappings"] = { status: 200, body: { released: 0 } };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    const form = feed.querySelector("form[data-gauzy-map-other]") as Element;
    await mapGauzyWorker(
      posted(form, { worker_ref: "grace", employee_id: "emp-g", project_id: "proj-9" }),
    );
    expect(JSON.parse(sent("PUT", "/v1/seller-workspace/gauzy/mappings")[0]?.body ?? "")).toEqual({
      worker_kind: "member",
      worker_ref: "grace",
      employee_id: "emp-g",
      project_id: "proj-9",
    });
  });

  it("retry and disconnect post no body to their routes; the seller's go to /v1/my/gauzy", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    writes["POST /v1/my/gauzy/retry"] = { status: 200, body: { retried: 2 } };
    writes["POST /v1/my/gauzy/disconnect"] = { status: 200, body: { connection: {}, note: "" } };
    const feed = section((await settingsPage()).html, "settings-gauzy");
    expect(
      await retryGauzy(posted(feed.querySelector("form[data-gauzy-retry]") as Element)),
    ).toEqual({
      ok: true,
      value: { retried: 2 },
    });
    expect(
      await disconnectGauzy(posted(feed.querySelector("form[data-gauzy-disconnect]") as Element)),
    ).toEqual({ ok: true, value: { disconnected: true } });
    for (const path of ["/v1/my/gauzy/retry", "/v1/my/gauzy/disconnect"]) {
      const [post] = sent("POST", path);
      expect(post?.body, path).toBeNull();
      expect(post?.headers["ever-now-workspace"], path).toBeUndefined();
    }
    // Control: the workspace's forms name their workspace.
    writes["POST /v1/seller-workspace/gauzy/retry"] = { status: 200, body: { retried: 0 } };
    const workspaceFeed = section((await workspacePage()).html, "workspace-gauzy");
    await retryGauzy(posted(workspaceFeed.querySelector("form[data-gauzy-retry]") as Element));
    expect(sent("POST", "/v1/seller-workspace/gauzy/retry")[0]?.headers["ever-now-workspace"]).toBe(
      "ws-1",
    );
  });

  it("a refused write comes back in the API's words; a missing route as the feed being off", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    writes["POST /v1/seller-workspace/gauzy/retry"] = {
      status: 403,
      body: {
        detail: "forbidden: only an owner or admin can retry Gauzy records",
        code: "forbidden",
      },
    };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    const form = feed.querySelector("form[data-gauzy-retry]") as Element;
    expect(await retryGauzy(posted(form))).toEqual({
      ok: false,
      error: "only an owner or admin can retry Gauzy records",
    });
    // The plugin switched off between the read and the post: the route is gone.
    delete writes["POST /v1/seller-workspace/gauzy/retry"];
    expect(await retryGauzy(posted(form))).toEqual({ ok: false, error: GAUZY_OFF });
  });
});

describe("the refresh token, after a connect", () => {
  it("reaches the API once, and is in no result, no flash cookie, no page and no log after", async () => {
    const logged = vi.spyOn(console, "log");
    const errored = vi.spyOn(console, "error");
    const warned = vi.spyOn(console, "warn");

    // The owner's page before: nothing connected yet, so the form is the first connect.
    const before = section((await workspacePage()).html, "workspace-gauzy");
    const form = before.querySelector("form[data-gauzy-connect]") as Element;
    writes["PUT /v1/seller-workspace/gauzy"] = {
      status: 200,
      body: {
        connection: CONNECTION,
        employees: Array.from({ length: 12 }, (_, i) => ({
          id: `emp-${i}`,
          name: i === 0 ? "<b>Ada</b> Lovelace" : `Person ${i}`,
        })),
      },
    };

    // What the browser posts with script off, through the action's whole body.
    const body = posted(form, {
      api_url: "https://api.gauzy.example",
      tenant_id: "tenant-1",
      organization_id: "org-1",
      default_project_id: "",
      refresh_token: TOKEN,
    });
    const result = await connectFromForm(body, serverHalf);

    // 1. The API got it, once, in the body its `ConnectBody` takes — and nowhere else.
    const puts = sent("PUT", "/v1/seller-workspace/gauzy");
    expect(puts).toHaveLength(1);
    expect(JSON.parse(puts[0]?.body ?? "")).toEqual({
      api_url: "https://api.gauzy.example",
      tenant_id: "tenant-1",
      organization_id: "org-1",
      refresh_token: TOKEN,
    });
    expect(puts[0]?.headers["ever-now-workspace"]).toBe("ws-1");
    for (const request of requests) {
      expect(request.path, "a URL").not.toContain(TOKEN);
      expect(JSON.stringify(request.headers), "a header").not.toContain(TOKEN);
    }

    // 2. The action's result — what the script-on path serialises back to the browser.
    expect(result.ok).toBe(true);
    expect(JSON.stringify(result)).not.toContain(TOKEN);

    // 3. The no-JS answer: SolidStart redirects back and writes this cookie, built exactly as
    //    `handleNoJS` builds it, from the posted object the action received.
    const flash = noJsFlash(result, body);
    expect(flash).not.toContain(encodeURIComponent(TOKEN));
    expect(flash.length, "the cookie a browser keeps is at most 4 KB").toBeLessThan(4_000);
    // Control: the same cookie built from a form the token was NOT taken out of does carry it.
    const untaken = new URLSearchParams([...body.entries(), ["refresh_token", TOKEN]]);
    expect(encodeURIComponent(JSON.stringify({ input: [[...untaken.entries()]] }))).toContain(
      encodeURIComponent(TOKEN),
    );

    // 4. The page that answers the connect, as the no-JS reload renders it from that cookie.
    gauzyRead = { status: 200, body: connectedRead() };
    const { html } = await workspacePage({
      input: [new Map(body.entries())],
      url: String(gauzyConnectAction),
      pending: false,
      result,
    });
    expect(html).not.toContain(TOKEN);
    const after = section(html, "workspace-gauzy");
    expect(after.querySelector('input[name="refresh_token"]')?.hasAttribute("value")).toBe(false);
    // Control: the answer DID render — the line, and the employees with their names escaped.
    const text = textOf(after);
    expect(text).toContain(
      "Connected. Gauzy answered the test call and listed 12 employees. The first 10 are listed here.",
    );
    expect(after.querySelectorAll("[data-gauzy-employee]")).toHaveLength(10);
    expect(text).toContain("<b>Ada</b> Lovelace");
    expect(html).not.toContain("<b>Ada</b>");

    // 5. No console line, anywhere along the way, carried it.
    for (const spy of [logged, errored, warned]) {
      for (const call of spy.mock.calls) expect(JSON.stringify(call)).not.toContain(TOKEN);
    }
  });

  it("control: a value the page does render is found, so the absence above is about the token", async () => {
    gauzyRead = { status: 200, body: connectedRead({ status_reason: TOKEN }) };
    expect((await workspacePage()).html).toContain(TOKEN);
  });

  it("the page draws nothing from a submission's posted fields, so even a flash holding it would not echo it", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    const { html } = await workspacePage({
      input: [
        new Map([
          ["refresh_token", TOKEN],
          ["w", "ws-1"],
        ]),
      ],
      url: String(gauzyConnectAction),
      pending: false,
      result: {
        ok: false,
        error: "Gauzy did not answer while exchanging the refresh token: timed out",
      },
    });
    expect(html).not.toContain(TOKEN);
    // Control: the submission was read — its refusal is on the page.
    expect(textOf(section(html, "workspace-gauzy"))).toContain(
      "Gauzy did not answer while exchanging the refresh token: timed out",
    );
  });

  it("a refused connect is the API's sentence, and the token is still out of the posted form", async () => {
    writes["PUT /v1/my/gauzy"] = {
      status: 422,
      body: {
        detail:
          "gauzy_refused: the connector user lacks ALLOW_DELETE_TIME in Gauzy: give its role those permissions, then connect again with a fresh refresh token (the one entered was spent by this test)",
        code: "gauzy_refused",
      },
    };
    const feed = section((await settingsPage()).html, "settings-gauzy");
    const body = posted(feed.querySelector("form[data-gauzy-connect]") as Element, {
      api_url: "https://api.gauzy.example",
      tenant_id: "t",
      organization_id: "o",
      refresh_token: TOKEN,
    });
    const result = await connectFromForm(body, serverHalf);
    expect(result).toEqual({
      ok: false,
      error:
        "the connector user lacks ALLOW_DELETE_TIME in Gauzy: give its role those permissions, then connect again with a fresh refresh token (the one entered was spent by this test)",
    });
    expect(JSON.stringify([...body.entries()])).not.toContain(TOKEN);
    expect(sent("PUT", "/v1/my/gauzy")[0]?.headers["ever-now-workspace"]).toBeUndefined();
  });

  it("a form posted with no token is refused before any call reaches the API", async () => {
    const before = requests.length;
    const body = new URLSearchParams({
      w: "ws-1",
      api_url: "https://api.gauzy.example",
      tenant_id: "t",
      organization_id: "o",
      refresh_token: "   ",
    });
    expect(await connectFromForm(body, serverHalf)).toEqual({
      ok: false,
      error: "paste the connector user's refresh token",
    });
    expect(requests.length).toBe(before);
  });
});

describe("the connect action's wiring: the token is gone before anything can throw", () => {
  /** A form posted with the token, as the owner's page draws it. */
  async function postedWithToken(): Promise<URLSearchParams> {
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    return posted(feed.querySelector("form[data-gauzy-connect]") as Element, {
      api_url: "https://api.gauzy.example",
      tenant_id: "tenant-1",
      organization_id: "org-1",
      refresh_token: TOKEN,
    });
  }

  it("an import that throws leaves the token out of the form and out of the flash", async () => {
    const body = await postedWithToken();
    const before = requests.length;
    const failure = new Error("Cannot find module '~/server/gauzy'");
    await expect(connectFromForm(body, () => Promise.reject(failure))).rejects.toBe(failure);
    // The thrown path's cookie, as `handleNoJS(x, request, parsed, true)` writes it.
    expect(noJsFlash(failure, body, true)).not.toContain(encodeURIComponent(TOKEN));
    expect(JSON.stringify([...body.entries()])).not.toContain(TOKEN);
    // Nothing reached the API, and the other fields are still there for the cookie to carry.
    expect(requests.length).toBe(before);
    expect(body.get("api_url")).toBe("https://api.gauzy.example");
  });

  it("a connect that throws after loading leaves it out too", async () => {
    const body = await postedWithToken();
    const failure = new Error("fetch failed");
    const throwing: ConnectWith = async () => {
      throw failure;
    };
    await expect(connectFromForm(body, async () => throwing)).rejects.toBe(failure);
    expect(noJsFlash(failure, body, true)).not.toContain(encodeURIComponent(TOKEN));
  });

  it("control: the order it replaced (import first, then take the token) puts the token in the flash", async () => {
    const body = await postedWithToken();
    const failure = new Error("Cannot find module '~/server/gauzy'");
    const importFirst = async (form: PostedForm, load: () => Promise<ConnectWith>) => {
      const connect = await load();
      return connect(form, takeToken(form));
    };
    await expect(importFirst(body, () => Promise.reject(failure))).rejects.toBe(failure);
    expect(noJsFlash(failure, body, true)).toContain(encodeURIComponent(TOKEN));
  });

  it("control: with the real server half, the same call connects and the API gets the token once", async () => {
    writes["PUT /v1/seller-workspace/gauzy"] = {
      status: 200,
      body: { connection: CONNECTION, employees: [] },
    };
    const body = await postedWithToken();
    expect(await connectFromForm(body, serverHalf)).toEqual({
      ok: true,
      value: { employee_count: 0, employees: [] },
    });
    const puts = sent("PUT", "/v1/seller-workspace/gauzy");
    expect(puts).toHaveLength(1);
    expect(JSON.parse(puts[0]?.body ?? "").refresh_token).toBe(TOKEN);
  });

  it("the action's body is that one call, with nothing above it", () => {
    const source = readFileSync(path.join(__dirname, "dashboard", "gauzy-panel.tsx"), "utf8");
    const body = actionBody(source);
    expect(body, "gauzyConnectAction not found").not.toBeNull();
    expect(statements(body ?? "")).toEqual([
      '"use server"',
      'return connectFromForm(form, async () => (await import("~/server/gauzy")).connectGauzy)',
    ]);
    // Control: the body it replaced is four statements, and the same reader sees all of them.
    const replaced = [
      "export const gauzyConnectAction = action(async (form: FormData) => {",
      '  "use server";',
      "  const token = takeToken(form);",
      '  const { connectGauzy } = await import("~/server/gauzy");',
      "  return connectGauzy(form, token);",
      '}, "gauzy-connect");',
    ].join("\n");
    expect(statements(actionBody(replaced) ?? "")).toHaveLength(4);
  });
});

// ── N-11c: the employee picker, removing a mapping, paging the waiting list, a held account ──────

/** The organisation's employees as `GET …/gauzy/employees` answers them (sorted by the API). */
const EMPLOYEES = {
  employees: [
    { id: "emp-ada", name: "Ada Lovelace" },
    { id: "emp-atlas", name: "Atlas Bot" },
    { id: "emp-nameless", name: null },
  ],
  count: 3,
};

/** A refusal as the problem layer wraps one the Gauzy routes wrote with a code. */
const refusal = (status: number, code: string, sentence: string) => ({
  status,
  body: { detail: `${code}: ${sentence}`, code, status },
});

const options = (select: Element) =>
  [...select.querySelectorAll("option")].map((option) => [
    option.getAttribute("value"),
    textOf(option as unknown as Element),
  ]);

describe("N-11c: the mapping forms pick the employee from Gauzy's list", () => {
  it("each form is a picker over the organisation's employees, the mapped one selected", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    employeesAnswer = { status: 200, body: EMPLOYEES };
    const feed = section((await workspacePage()).html, "workspace-gauzy");

    // Read through the workspace's own route, as the person.
    const [asked] = sent("GET", "/v1/seller-workspace/gauzy/employees");
    expect(asked?.headers["ever-now-workspace"]).toBe("ws-1");
    expect(asked?.headers["x-ever-now-session"]).toBe(SESSION);

    expect(feed.querySelectorAll('input[name="employee_id"]')).toHaveLength(0);
    expect(feed.querySelector("[data-gauzy-typed-employee]")).toBeNull();
    const ada = feed.querySelector(
      '[data-gauzy-mapping-row="member:ada"] select[name="employee_id"]',
    ) as Element;
    // Not `required`: "Or another employee id" may be the answer, and the API refuses neither.
    expect(ada.hasAttribute("required")).toBe(false);
    expect(options(ada)).toEqual([
      ["", "Pick an employee"],
      ["emp-ada", "Ada Lovelace · emp-ada"],
      ["emp-atlas", "Atlas Bot · emp-atlas"],
      ["emp-nameless", "emp-nameless"],
    ]);
    expect(ada.querySelector("option[selected]")?.getAttribute("value")).toBe("emp-ada");
    // An unmapped row starts on the empty choice, so it cannot be saved without a pick.
    const atlas = feed.querySelector(
      '[data-gauzy-mapping-row="account:atlas"] select[name="employee_id"]',
    ) as Element;
    expect(atlas.querySelector("option[selected]")?.getAttribute("value")).toBe("");
    // The table names the mapped employee, and "map another worker" picks too.
    expect(
      textOf(feed.querySelector('[data-gauzy-mapping-row="member:ada"]') as Element),
    ).toContain("Ada Lovelace · emp-ada");
    expect(
      feed.querySelector('form[data-gauzy-map-other] select[name="employee_id"]'),
    ).not.toBeNull();
    // Every picker has the escape for an employee the list does not hold.
    expect(feed.querySelectorAll('input[name="employee_other"]')).toHaveLength(3);

    // What a browser with script off posts for a pick: the API's mapping body.
    writes["PUT /v1/seller-workspace/gauzy/mappings"] = { status: 200, body: { released: 1 } };
    const form = feed.querySelector(
      '[data-gauzy-mapping-row="account:atlas"] form[data-gauzy-map]',
    ) as Element;
    expect(await mapGauzyWorker(posted(form, { employee_id: "emp-atlas" }))).toEqual({
      ok: true,
      value: { released: 1 },
    });
    expect(JSON.parse(sent("PUT", "/v1/seller-workspace/gauzy/mappings")[0]?.body ?? "")).toEqual({
      worker_kind: "account",
      worker_ref: "atlas",
      employee_id: "emp-atlas",
    });
  });

  it("a mapped employee Gauzy no longer lists stays the selected choice, so a save keeps it", async () => {
    gauzyRead = {
      status: 200,
      body: {
        ...connectedRead(),
        mappings: [
          { worker_kind: "member", worker_ref: "ada", employee_id: "emp-gone", project_id: null },
        ],
      },
    };
    employeesAnswer = { status: 200, body: EMPLOYEES };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    const row = feed.querySelector('[data-gauzy-mapping-row="member:ada"]') as Element;
    const chosen = row.querySelector("select option[selected]") as Element;
    expect(chosen.getAttribute("value")).toBe("emp-gone");
    expect(textOf(chosen)).toBe("emp-gone (not in Gauzy's list now)");
    writes["PUT /v1/seller-workspace/gauzy/mappings"] = { status: 200, body: { released: 0 } };
    await mapGauzyWorker(
      posted(row.querySelector("form[data-gauzy-map]") as Element, { project_id: "p-2" }),
    );
    expect(
      JSON.parse(sent("PUT", "/v1/seller-workspace/gauzy/mappings")[0]?.body ?? "").employee_id,
    ).toBe("emp-gone");
  });

  it("only when the list cannot be read does a form take a typed id, and the page says why", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    employeesAnswer = refusal(
      409,
      "gauzy_busy",
      "Ever Now is writing this feed's records to Gauzy right now, so the employee list was not read. Reload in a minute to pick from it.",
    );
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(feed.querySelectorAll('select[name="employee_id"]')).toHaveLength(0);
    // Both rows and "map another worker".
    expect(feed.querySelectorAll('input[name="employee_id"]')).toHaveLength(3);
    expect(textOf(feed.querySelector("[data-gauzy-typed-employee]") as Element)).toBe(
      "Gauzy's employee list could not be read, so each mapping takes a typed employee id. Why: Ever Now is writing this feed's records to Gauzy right now, so the employee list was not read. Reload in a minute to pick from it.",
    );
    // A fallback, not an error: nothing in the panel is an alert.
    expect(feed.querySelectorAll("[role=alert]")).toHaveLength(0);

    // An API that has no employee route says so in its own words.
    employeesAnswer = { status: 404, body: ROUTER_404 };
    const older = section((await workspacePage()).html, "workspace-gauzy");
    expect(textOf(older.querySelector("[data-gauzy-typed-employee]") as Element)).toContain(
      "Why: this deployment's API does not list Gauzy's employees",
    );
  });

  it("a list that takes too long falls back to the typed id, saying so", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    employeesAnswer = "timeout";
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(textOf(feed.querySelector("[data-gauzy-typed-employee]") as Element)).toContain(
      "Why: Gauzy took too long to list the organisation's employees. Reload to try again",
    );
    // The page asked with a deadline; the feed's own read did not need one.
    expect(sent("GET", "/v1/seller-workspace/gauzy/employees")[0]?.signal).toBe(true);
    expect(sent("GET", "/v1/seller-workspace/gauzy")[0]?.signal).toBe(false);
  });

  it("a member gets no picker, no Remove and no sentence about the list", async () => {
    role = "member";
    gauzyRead = { status: 200, body: connectedRead() };
    employeesAnswer = refusal(
      403,
      "role_read_only",
      "members of a workspace read; owners and admins make changes",
    );
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(
      feed.querySelectorAll("form, select, [data-gauzy-typed-employee], [data-gauzy-unmap]"),
    ).toHaveLength(0);
    // Control: the mapping table is there, naming the mapped employee by id.
    expect(
      textOf(feed.querySelector('[data-gauzy-mapping-row="member:ada"]') as Element),
    ).toContain("emp-ada");
  });

  it("a reader who cannot change the feed costs Gauzy nothing: the list is not even asked for", async () => {
    role = "member";
    gauzyRead = { status: 200, body: connectedRead() };
    employeesAnswer = { status: 200, body: EMPLOYEES };
    await workspacePage();
    expect(sent("GET", "/v1/seller-workspace/gauzy")).toHaveLength(1);
    expect(sent("GET", "/v1/seller-workspace/gauzy/employees")).toHaveLength(0);
    // Control: an admin's page asks once, through the workspace's route.
    requests = [];
    role = "admin";
    await workspacePage();
    expect(sent("GET", "/v1/seller-workspace/gauzy/employees")).toHaveLength(1);
    // The read's own word decides, not the role the page guessed: an owner's read that says the
    // reader may not write (a suspended workspace) asks for nothing either.
    requests = [];
    role = "owner";
    gauzyRead = { status: 200, body: { ...connectedRead(), can_write: false } };
    await workspacePage();
    expect(sent("GET", "/v1/seller-workspace/gauzy/employees")).toHaveLength(0);
  });

  it("a list that holds part of the organisation says so, and an id typed beside it is the mapping", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    employeesAnswer = { status: 200, body: { ...EMPLOYEES, total: 640, complete: false } };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(textOf(feed.querySelector("[data-gauzy-partial-employees]") as Element)).toBe(
      'Gauzy has 640 employees, and the list holds the first 3. For anyone not in it, type their id under "Or another employee id".',
    );
    // Still the picker, not the typed fallback.
    expect(feed.querySelector("[data-gauzy-typed-employee]")).toBeNull();
    writes["PUT /v1/seller-workspace/gauzy/mappings"] = { status: 200, body: { released: 0 } };
    const form = feed.querySelector(
      '[data-gauzy-mapping-row="account:atlas"] form[data-gauzy-map]',
    ) as Element;
    await mapGauzyWorker(posted(form, { employee_other: "emp-640" }));
    expect(
      JSON.parse(sent("PUT", "/v1/seller-workspace/gauzy/mappings")[0]?.body ?? "").employee_id,
    ).toBe("emp-640");
    // Control: a whole list draws no such sentence.
    employeesAnswer = { status: 200, body: { ...EMPLOYEES, total: 3, complete: true } };
    const whole = section((await workspacePage()).html, "workspace-gauzy");
    expect(whole.querySelector("[data-gauzy-partial-employees]")).toBeNull();
  });
});

describe("N-11c: removing a mapping", () => {
  it("a mapped row carries Remove, posting the API's removal body; an unmapped row has none", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    writes["POST /v1/seller-workspace/gauzy/mappings/remove"] = {
      status: 200,
      body: { removed: {}, note: "" },
    };
    const feed = section((await workspacePage()).html, "workspace-gauzy");
    expect(
      feed.querySelector('[data-gauzy-mapping-row="account:atlas"] form[data-gauzy-unmap]'),
    ).toBeNull();
    const form = feed.querySelector(
      '[data-gauzy-mapping-row="member:ada"] form[data-gauzy-unmap]',
    ) as Element;
    expect(form.getAttribute("method")).toBe("post");
    expect(textOf(form)).toBe("Remove");
    expect(await removeGauzyMapping(posted(form))).toEqual({ ok: true, value: { removed: true } });
    const [post] = sent("POST", "/v1/seller-workspace/gauzy/mappings/remove");
    expect(JSON.parse(post?.body ?? "")).toEqual({ worker_kind: "member", worker_ref: "ada" });
    expect(post?.headers["ever-now-workspace"]).toBe("ws-1");
    expect(post?.headers["x-ever-now-session"]).toBe(SESSION);
    expect(post?.headers["content-type"]).toBe("application/json");

    // The same form posted again (a double submit with script off): the mapping is already gone,
    // which is what was asked for — the page says it was removed, not that something failed.
    writes["POST /v1/seller-workspace/gauzy/mappings/remove"] = refusal(
      404,
      "gauzy_unknown_mapping",
      "no mapping for the member `ada` in this Gauzy feed",
    );
    expect(await removeGauzyMapping(posted(form))).toEqual({ ok: true, value: { removed: true } });
    // Control: any other refusal comes back in the API's words.
    writes["POST /v1/seller-workspace/gauzy/mappings/remove"] = refusal(
      403,
      "role_read_only",
      "members of a workspace read; owners and admins make changes",
    );
    expect(await removeGauzyMapping(posted(form))).toEqual({
      ok: false,
      error: "members of a workspace read; owners and admins make changes",
    });
    // And a missing route is the feed being off, not a removal.
    delete writes["POST /v1/seller-workspace/gauzy/mappings/remove"];
    expect(await removeGauzyMapping(posted(form))).toEqual({ ok: false, error: GAUZY_OFF });
  });

  it("the seller's own Remove goes to /v1/my/gauzy and names no workspace", async () => {
    gauzyRead = {
      status: 200,
      body: {
        ...connectedRead(),
        mappings: [
          {
            worker_kind: "account",
            worker_ref: "atlas",
            employee_id: "emp-atlas",
            project_id: null,
          },
        ],
      },
    };
    writes["POST /v1/my/gauzy/mappings/remove"] = { status: 200, body: { removed: {} } };
    const feed = section((await settingsPage()).html, "settings-gauzy");
    const form = feed.querySelector(
      '[data-gauzy-mapping-row="account:atlas"] form[data-gauzy-unmap]',
    ) as Element;
    await removeGauzyMapping(posted(form));
    const [post] = sent("POST", "/v1/my/gauzy/mappings/remove");
    expect(JSON.parse(post?.body ?? "")).toEqual({ worker_kind: "account", worker_ref: "atlas" });
    expect(post?.headers["ever-now-workspace"]).toBeUndefined();
    // Control: nothing went to the workspace's route.
    expect(sent("POST", "/v1/seller-workspace/gauzy/mappings/remove")).toHaveLength(0);
  });
});

describe("N-11c: the waiting list pages with links that work without script", () => {
  const read = (page: { previous: string | null; next: string | null }) => ({
    ...connectedRead(),
    needs_mapping: 120,
    attention_page: { limit: 50, ...page },
  });
  const urlOf = (link: Element | null) =>
    new URL(link?.getAttribute("href") ?? "", "http://ever.test");

  it("Next and Previous are plain links to the same page, its query kept, the cursor replaced", async () => {
    gauzyRead = { status: 200, body: read({ previous: null, next: "2026-11-02|ever-now:k-49" }) };
    const first = section(
      (
        await render(
          "/dashboard/workspace?w=ws-1&kind=agent",
          "/dashboard/workspace",
          WorkspacePage,
        )
      ).html,
      "workspace-gauzy",
    );
    expect(first.querySelector("[data-gauzy-previous]")).toBeNull();
    const next = first.querySelector("[data-gauzy-next]");
    expect(next?.tagName).toBe("A");
    const nextUrl = urlOf(next);
    expect(nextUrl.pathname).toBe("/dashboard/workspace");
    expect(nextUrl.searchParams.get("w")).toBe("ws-1");
    expect(nextUrl.searchParams.get("kind")).toBe("agent");
    expect(nextUrl.searchParams.get("gauzy_after")).toBe("2026-11-02|ever-now:k-49");
    expect(nextUrl.hash).toBe("#gauzy");
    // The counts are whole, the page is the oldest.
    expect(textOf(first)).toContain("The 3 oldest of 122, oldest first.");

    // Following it with script off: the server reads that page from the API.
    requests = [];
    gauzyRead = {
      status: 200,
      body: read({ previous: "2026-11-02|ever-now:k-50", next: "2026-11-03|ever-now:k-99" }),
    };
    const second = section(
      (await render(`${nextUrl.pathname}${nextUrl.search}`, "/dashboard/workspace", WorkspacePage))
        .html,
      "workspace-gauzy",
    );
    const [asked] = sent("GET", "/v1/seller-workspace/gauzy");
    expect(new URLSearchParams(asked?.search).get("attention_after")).toBe(
      "2026-11-02|ever-now:k-49",
    );
    expect(new URLSearchParams(asked?.search).get("attention_before")).toBeNull();
    expect(textOf(second)).toContain("3 of 122, oldest first, continuing from the previous page.");
    const previousUrl = urlOf(second.querySelector("[data-gauzy-previous]"));
    expect(previousUrl.searchParams.get("gauzy_before")).toBe("2026-11-02|ever-now:k-50");
    expect(previousUrl.searchParams.get("gauzy_after")).toBeNull();
    expect(previousUrl.searchParams.get("kind")).toBe("agent");
    expect(urlOf(second.querySelector("[data-gauzy-next]")).searchParams.get("gauzy_after")).toBe(
      "2026-11-03|ever-now:k-99",
    );

    // And back: the page before asks the API with `attention_before`.
    requests = [];
    await render(
      `${previousUrl.pathname}${previousUrl.search}`,
      "/dashboard/workspace",
      WorkspacePage,
    );
    expect(
      new URLSearchParams(sent("GET", "/v1/seller-workspace/gauzy")[0]?.search).get(
        "attention_before",
      ),
    ).toBe("2026-11-02|ever-now:k-50");
  });

  it("control: a read with no page facts, or a single page, draws no pager", async () => {
    gauzyRead = { status: 200, body: connectedRead() };
    expect(
      section((await workspacePage()).html, "workspace-gauzy").querySelector("[data-gauzy-pages]"),
    ).toBeNull();
    gauzyRead = { status: 200, body: read({ previous: null, next: null }) };
    expect(
      section((await workspacePage()).html, "workspace-gauzy").querySelector("[data-gauzy-pages]"),
    ).toBeNull();
    // And the first page asks the API for no cursor at all.
    expect(sent("GET", "/v1/seller-workspace/gauzy").every((r) => r.search === "")).toBe(true);
  });

  it("the seller's settings page the same way, through /v1/my/gauzy", async () => {
    gauzyRead = { status: 200, body: read({ previous: null, next: "2026-11-02|k-49" }) };
    const first = section((await settingsPage()).html, "settings-gauzy");
    const nextUrl = urlOf(first.querySelector("[data-gauzy-next]"));
    expect(nextUrl.pathname).toBe("/dashboard/settings");
    expect(nextUrl.searchParams.get("gauzy_after")).toBe("2026-11-02|k-49");
    requests = [];
    await render(`${nextUrl.pathname}${nextUrl.search}`, "/dashboard/settings", SettingsPage);
    const [asked] = sent("GET", "/v1/my/gauzy");
    expect(new URLSearchParams(asked?.search).get("attention_after")).toBe("2026-11-02|k-49");
    expect(asked?.headers["ever-now-workspace"]).toBeUndefined();
  });
});

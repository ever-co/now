// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

import {
  clearToken,
  connectBody,
  connectedLine,
  connectedSummary,
  connectFinished,
  EMPLOYEES_BUDGET,
  EMPLOYEES_SHOWN,
  employeeLabel,
  employeesFrom,
  feedFrom,
  GAUZY_OFF,
  type GauzyAttention,
  isFeedOff,
  mappedEmployee,
  mappingBody,
  mappingRows,
  partialEmployeesLine,
  refusalOf,
  removeBody,
  retriedLine,
  takeToken,
  typedEmployeeLine,
  waitingListLine,
  waitingPageHref,
  waitingPageOf,
  waitingQuery,
} from "./gauzy";

/** The router's own 404, as the problem layer wraps it: a `detail`, and no `code`. */
const ROUTER_404 = JSON.stringify({
  type: "about:blank",
  title: "Not Found",
  status: 404,
  "x-ever-now-problem-types": false,
  detail: "not found",
});

/** A 404 one of the Gauzy routes wrote itself: it names its code. */
const NAMED_404 = JSON.stringify({
  type: "about:blank",
  title: "Not Found",
  status: 404,
  "x-ever-now-problem-types": false,
  detail: "gauzy_not_connected: there is no Gauzy connection to disconnect",
  code: "gauzy_not_connected",
});

const READ = {
  connection: {
    id: "01JGAUZY",
    api_url: "https://api.gauzy.example",
    tenant_id: "t-1",
    organization_id: "o-1",
    default_project_id: null,
    status: "active",
    status_reason: null,
    status_since: "2026-11-01T09:00:00Z",
    last_write_at: null,
    credential: "stored encrypted; never returned",
  },
  backlog: 0,
  held_for_refusal_window: 0,
  written: 0,
  corrected_to_zero: 0,
  needs_mapping: 0,
  parked: 0,
  blocked_by_existing_time: 0,
  attention: [],
  mappings: [],
};

describe("feedFrom: the read's four states", () => {
  it("reads the router's 404 as a deployment without the plugin", () => {
    expect(feedFrom(404, ROUTER_404)).toEqual({ kind: "off" });
    // An empty body and the bare plain-text form are the same router answer.
    expect(feedFrom(404, "")).toEqual({ kind: "off" });
    expect(feedFrom(404, "not found")).toEqual({ kind: "off" });
  });

  it("control: a 404 the routes wrote themselves is a refusal, printed in their words", () => {
    expect(feedFrom(404, NAMED_404)).toEqual({
      kind: "unread",
      error: "there is no Gauzy connection to disconnect",
    });
    expect(feedFrom(404, "workspace_not_found: no such workspace").kind).toBe("unread");
    expect(isFeedOff(404, NAMED_404)).toBe(false);
    // Any other status is never "off", whatever its body.
    expect(isFeedOff(403, ROUTER_404)).toBe(false);
  });

  it("tells 'on, nothing connected' from a connected feed", () => {
    expect(feedFrom(200, JSON.stringify({ connection: null }))).toEqual({ kind: "none" });
    const connected = feedFrom(200, JSON.stringify(READ));
    expect(connected.kind).toBe("connected");
  });

  it("does not render a shape it cannot read", () => {
    expect(feedFrom(200, "{not json").kind).toBe("unread");
    expect(feedFrom(200, JSON.stringify({ connection: { id: "x" } })).kind).toBe("unread");
  });

  it("refusalOf names a missing route as the feed being off, and keeps every other sentence", () => {
    expect(refusalOf(404, ROUTER_404)).toBe(GAUZY_OFF);
    expect(
      refusalOf(
        403,
        JSON.stringify({
          detail: "console_only: the credential `ci` cannot connect Gauzy",
          code: "console_only",
        }),
      ),
    ).toBe("the credential `ci` cannot connect Gauzy");
  });
});

describe("takeToken: the token leaves the posted form first", () => {
  const TOKEN = "rt-unit-0f7c3b9e";

  for (const [name, make] of [
    ["FormData (script on)", () => new FormData()],
    ["URLSearchParams (script off)", () => new URLSearchParams()],
  ] as const) {
    it(`removes it from ${name}, and leaves the other fields`, () => {
      const form = make();
      form.append("w", "ws-1");
      form.append("api_url", "https://api.gauzy.example");
      form.append("refresh_token", `  ${TOKEN}\n`);
      // Control: the token is in the form before.
      expect([...form.entries()].flat().join(" ")).toContain(TOKEN);
      expect(takeToken(form)).toBe(TOKEN);
      // What SolidStart's no-JS answer copies into its `flash` cookie.
      const flashed = JSON.stringify([...form.entries()]);
      expect(flashed).not.toContain(TOKEN);
      expect(flashed).toContain("https://api.gauzy.example");
      expect(form.get("w")).toBe("ws-1");
    });
  }
});

describe("connectBody and mappingBody: what the API's deny_unknown_fields structs take", () => {
  const form = (fields: Record<string, string>) => new URLSearchParams(fields);

  it("builds exactly the five connect fields, the project only when given", () => {
    const built = connectBody(
      form({
        w: "ws-1",
        api_url: " https://api.gauzy.example ",
        tenant_id: "t-1",
        organization_id: "o-1",
        default_project_id: "p-1",
      }),
      "rt",
    );
    expect(built).toEqual({
      ok: true,
      body: {
        api_url: "https://api.gauzy.example",
        tenant_id: "t-1",
        organization_id: "o-1",
        default_project_id: "p-1",
        refresh_token: "rt",
      },
    });
    const bare = connectBody(
      form({ api_url: "https://a.example", tenant_id: "t", organization_id: "o" }),
      "rt",
    );
    expect(bare.ok && Object.keys(bare.body)).toEqual([
      "api_url",
      "tenant_id",
      "organization_id",
      "refresh_token",
    ]);
  });

  it("refuses a form with no token or a missing id, before any call", () => {
    const fields = { api_url: "https://a.example", tenant_id: "t", organization_id: "o" };
    expect(connectBody(form(fields), "")).toEqual({
      ok: false,
      error: "paste the connector user's refresh token",
    });
    expect(connectBody(form({ ...fields, tenant_id: " " }), "rt").ok).toBe(false);
  });

  it("builds a mapping, dropping a blank project, and refuses an unknown kind", () => {
    expect(
      mappingBody(
        form({
          w: "",
          worker_kind: "account",
          worker_ref: "atlas",
          employee_id: "e-1",
          project_id: "",
        }),
      ),
    ).toEqual({
      ok: true,
      body: { worker_kind: "account", worker_ref: "atlas", employee_id: "e-1" },
    });
    expect(
      mappingBody(
        form({ worker_kind: "member", worker_ref: "ada", employee_id: "e-2", project_id: "p-9" }),
      ),
    ).toEqual({
      ok: true,
      body: { worker_kind: "member", worker_ref: "ada", employee_id: "e-2", project_id: "p-9" },
    });
    expect(mappingBody(form({ worker_kind: "robot", worker_ref: "x", employee_id: "e" })).ok).toBe(
      false,
    );
    expect(mappingBody(form({ worker_kind: "account", worker_ref: "x" })).ok).toBe(false);
  });
});

describe("the token field after a connect answers (script on)", () => {
  it("counts every answer as finished: accepted, refused and thrown, but not one still pending", () => {
    expect(connectFinished({ result: { ok: true, value: {} } })).toBe(true);
    expect(connectFinished({ result: { ok: false, error: "Gauzy refused the test call" } })).toBe(
      true,
    );
    expect(connectFinished({ error: new Error("fetch failed") })).toBe(true);
    // Control: a submission in flight has neither.
    expect(connectFinished({})).toBe(false);
  });

  /** The connect form as the server drew it for a reconnect, then edited by a person. */
  function typedForm(): { form: HTMLFormElement; url: HTMLInputElement; token: HTMLInputElement } {
    document.body.innerHTML = [
      "<form>",
      '<input name="api_url" value="https://stored.gauzy.example">',
      '<input name="tenant_id" value="tenant-stored">',
      '<input name="refresh_token" type="password">',
      "</form>",
    ].join("");
    const form = document.querySelector("form") as HTMLFormElement;
    const url = form.querySelector('input[name="api_url"]') as HTMLInputElement;
    const token = form.querySelector('input[name="refresh_token"]') as HTMLInputElement;
    url.value = "https://typed.gauzy.example";
    token.value = "rt-spent-by-the-test";
    return { form, url, token };
  }

  it("empties the token field and keeps what the person typed in the others", () => {
    const { form, url, token } = typedForm();
    clearToken(form);
    expect(token.value).toBe("");
    expect(url.value).toBe("https://typed.gauzy.example");
    // No form (it has not mounted) is not an error.
    expect(() => clearToken(undefined)).not.toThrow();
  });

  it("control: form.reset() would throw the typed URL away for the server-drawn one", () => {
    const { form, url, token } = typedForm();
    form.reset();
    expect(token.value).toBe("");
    expect(url.value).toBe("https://stored.gauzy.example");
  });
});

describe("connectedSummary: what travels back to the page", () => {
  it("keeps the whole count and the first employees, names cut short", () => {
    const employees = Array.from({ length: 25 }, (_, i) => ({
      id: `e-${i}`,
      name: i === 0 ? "A".repeat(90) : `Person ${i}`,
    }));
    const summary = connectedSummary({ connection: {}, employees });
    expect(summary.employee_count).toBe(25);
    expect(summary.employees).toHaveLength(EMPLOYEES_SHOWN);
    expect(summary.employees[0]?.name).toHaveLength(40);
    expect(connectedLine(summary)).toContain("listed 25 employees");
    expect(connectedLine(summary)).toContain(`The first ${EMPLOYEES_SHOWN} are listed here.`);
    // A result the size of a whole organisation would not survive the no-JS cookie; this one
    // does with room to spare, whatever the organisation's size.
    expect(encodeURIComponent(JSON.stringify(summary)).length).toBeLessThan(2_000);
  });

  /** The no-JS `flash` cookie for a connect that succeeded, as `handleNoJS` writes it. */
  const flashCookie = (value: unknown) =>
    `flash=${encodeURIComponent(
      JSON.stringify({
        url: "/_server?id=src_dashboard_gauzy-panel_tsx--gauzyConnectAction_1&name=gauzy-connect",
        result: { ok: true, value },
        thrown: false,
        error: false,
        input: [
          [
            ["w", "01JGWORKSPACE00000000000000"],
            ["api_url", "https://api.gauzy.example"],
            ["tenant_id", "6f1c2a3e-8b4d-4c5e-9f60-7a8b9c0d1e2f"],
            ["organization_id", "0a1b2c3d-4e5f-4061-8273-94a5b6c7d8e9"],
            ["default_project_id", "11111111-2222-4333-8444-555555555555"],
          ],
        ],
      }),
    )}`;

  it("caps ids too, and holds the cookie under 4 KB whatever Gauzy sends", () => {
    // A Gauzy that answers with ids and names far beyond its own (a UUID is 36 characters), in
    // characters that encode to nine bytes each.
    const employees = Array.from({ length: 12 }, (_, i) => ({
      id: `${"义".repeat(4_000)}-${i}`,
      name: "名".repeat(300),
    }));
    const summary = connectedSummary({ employees });
    expect(summary.employee_count).toBe(12);
    // The caps are what let one through the budget: an uncut id would cost the whole budget and
    // list nobody. (Without this the loop below could pass by running zero times.)
    expect(summary.employees.length).toBeGreaterThan(0);
    for (const employee of summary.employees) {
      // Cut to 64 characters and marked, so a cut id cannot pass for a whole one.
      expect(Array.from(employee.id)).toHaveLength(65);
      expect(employee.id.endsWith("…")).toBe(true);
      expect(Array.from(employee.name ?? "")).toHaveLength(40);
    }
    expect(encodeURIComponent(JSON.stringify(summary.employees)).length).toBeLessThanOrEqual(
      EMPLOYEES_BUDGET,
    );
    expect(flashCookie(summary).length).toBeLessThan(4_096);
    // Control: the list as Gauzy sent it would not fit — the cap is what makes the cookie survive.
    expect(flashCookie({ employee_count: 12, employees }).length).toBeGreaterThan(4_096);
  });

  it("control: a real Gauzy id is kept whole, and an ordinary organisation's ten all fit", () => {
    const employees = Array.from({ length: 12 }, (_, i) => ({
      id: `6f1c2a3e-8b4d-4c5e-9f60-7a8b9c0d1e${String(i).padStart(2, "0")}`,
      name: `Employee number ${i} of the organisation, full name`,
    }));
    const summary = connectedSummary({ employees });
    expect(summary.employees).toHaveLength(EMPLOYEES_SHOWN);
    expect(summary.employees[3]?.id).toBe(employees[3]?.id);
    expect(flashCookie(summary).length).toBeLessThan(4_096);
  });

  it("control: a small organisation is listed whole, with no 'first' line", () => {
    const summary = connectedSummary({ employees: [{ id: "e-1", name: null }] });
    expect(summary).toEqual({ employee_count: 1, employees: [{ id: "e-1", name: null }] });
    expect(connectedLine(summary)).toBe(
      "Connected. Gauzy answered the test call and listed 1 employee.",
    );
  });

  it("says plainly when there was nothing to retry", () => {
    expect(retriedLine(0)).toBe("Nothing was waiting to be retried.");
    expect(retriedLine(3)).toBe("3 records went back to the writer.");
  });
});

describe("waitingListLine: the list is capped, the counts are not", () => {
  const one = {
    record_key: "k",
    state: "parked",
    worker_kind: "account",
    worker_ref: "atlas",
    billing_day: "2026-11-01",
    minutes: 60,
    reason: null,
  };

  it("says when the read listed only the oldest", () => {
    expect(
      waitingListLine({
        needs_mapping: 40,
        parked: 30,
        blocked_by_existing_time: 3,
        attention: Array.from({ length: 50 }, () => one),
      }),
    ).toBe("The 50 oldest of 73, oldest first.");
  });

  it("control: a whole list says only its order", () => {
    expect(
      waitingListLine({
        needs_mapping: 0,
        parked: 1,
        blocked_by_existing_time: 0,
        attention: [one],
      }),
    ).toBe("Oldest first.");
  });
});

describe("mappingRows: who the table lists", () => {
  const waiting = (kind: string, ref: string): GauzyAttention => ({
    record_key: `k-${ref}`,
    state: "needs_mapping",
    worker_kind: kind,
    worker_ref: ref,
    billing_day: "2026-11-01",
    minutes: 60,
    reason: "no Gauzy employee is mapped",
  });

  it("lists the known workers, then mapped ones, then unmapped ones a record names, once each", () => {
    const rows = mappingRows(
      [
        { kind: "account", ref: "atlas" },
        { kind: "account", ref: "nova" },
      ],
      [
        { worker_kind: "account", worker_ref: "nova", employee_id: "e-2", project_id: null },
        { worker_kind: "instance", worker_ref: "i-7", employee_id: "e-7", project_id: "p-1" },
      ],
      [waiting("account", "atlas"), waiting("account", "atlas"), waiting("member", "ada")],
    );
    expect(rows.map((row) => `${row.kind}:${row.ref}`)).toEqual([
      "account:atlas",
      "account:nova",
      "instance:i-7",
      "member:ada",
    ]);
    expect(rows[0]).toMatchObject({ employee_id: null, waiting: 2 });
    expect(rows[1]).toMatchObject({ employee_id: "e-2", waiting: 0 });
    expect(rows[2]).toMatchObject({ project_id: "p-1" });
  });

  it("control: a parked record does not add a row (only a missing mapping does)", () => {
    const parked = { ...waiting("member", "ada"), state: "parked" };
    expect(mappingRows([], [], [parked])).toEqual([]);
  });
});

describe("employeesFrom: the picker, or the typed id and why", () => {
  it("lists the employees the route answered, names trimmed, nameless ones by id", () => {
    const list = employeesFrom(
      200,
      JSON.stringify({
        employees: [
          { id: "e-1", name: "  Ada  " },
          { id: "e-2", name: null },
          { id: "", name: "no id" },
          { name: "missing id" },
        ],
        count: 4,
      }),
    );
    expect(list).toEqual({
      kind: "listed",
      employees: [
        { id: "e-1", name: "Ada" },
        { id: "e-2", name: null },
      ],
      total: null,
      complete: true,
    });
    expect(employeeLabel({ id: "e-1", name: "Ada" })).toBe("Ada · e-1");
    expect(employeeLabel({ id: "e-2", name: null })).toBe("e-2");
  });

  it("control: an empty organisation, a refusal or an unreadable answer is the typed id", () => {
    expect(employeesFrom(200, JSON.stringify({ employees: [], count: 0 }))).toEqual({
      kind: "typed",
      reason: "Gauzy listed no employees in this organisation",
    });
    expect(employeesFrom(200, "<html>")).toEqual({
      kind: "typed",
      reason: "the employee list came back in a shape this page cannot read",
    });
    const busy = JSON.stringify({
      detail: "gauzy_busy: Ever Now is writing this feed's records to Gauzy right now",
      code: "gauzy_busy",
      status: 409,
    });
    expect(employeesFrom(409, busy)).toEqual({
      kind: "typed",
      reason: "Ever Now is writing this feed's records to Gauzy right now",
    });
    // The router's own 404 here is an API without the route, not the feed being off.
    expect(employeesFrom(404, ROUTER_404)).toEqual({
      kind: "typed",
      reason: "this deployment's API does not list Gauzy's employees",
    });
    expect(typedEmployeeLine("why")).toBe(
      "Gauzy's employee list could not be read, so each mapping takes a typed employee id. Why: why",
    );
  });

  it("names a mapped employee from the list, and keeps a bare id the list does not know", () => {
    const list = {
      kind: "listed" as const,
      employees: [{ id: "e-1", name: "Ada" }],
      total: 1,
      complete: true,
    };
    expect(mappedEmployee("e-1", list)).toBe("Ada · e-1");
    expect(mappedEmployee("e-9", list)).toBe("e-9");
    expect(mappedEmployee("e-1", { kind: "typed", reason: "x" })).toBe("e-1");
    expect(mappedEmployee("e-1", undefined)).toBe("e-1");
  });
});

describe("a list that holds only part of the organisation", () => {
  it("is still the picker, says how much of Gauzy it holds, and the other id wins", () => {
    const list = employeesFrom(
      200,
      JSON.stringify({
        employees: [{ id: "e-1", name: "Ada" }],
        count: 1,
        total: 640,
        complete: false,
      }),
    );
    expect(list).toEqual({
      kind: "listed",
      employees: [{ id: "e-1", name: "Ada" }],
      total: 640,
      complete: false,
    });
    expect(partialEmployeesLine({ employees: [{}], total: 640 })).toBe(
      'Gauzy has 640 employees, and the list holds the first 1. For anyone not in it, type their id under "Or another employee id".',
    );
    expect(partialEmployeesLine({ employees: [{}, {}], total: null })).toContain(
      "Gauzy has more employees than the list holds the first 2.",
    );
    const picked = new URLSearchParams({
      worker_kind: "member",
      worker_ref: "ada",
      employee_id: "e-1",
      employee_other: " e-640 ",
    });
    expect(mappingBody(picked)).toEqual({
      ok: true,
      body: { worker_kind: "member", worker_ref: "ada", employee_id: "e-640" },
    });
    // Control: with the other id empty, the picker's choice is the mapping.
    picked.set("employee_other", "");
    expect(mappingBody(picked)).toEqual({
      ok: true,
      body: { worker_kind: "member", worker_ref: "ada", employee_id: "e-1" },
    });
  });
});

describe("removeBody: what RemoveMappingBody (deny_unknown_fields) takes", () => {
  it("builds exactly the two fields from a row's Remove form", () => {
    const form = new URLSearchParams({ w: "ws-1", worker_kind: "member", worker_ref: " ada " });
    expect(removeBody(form)).toEqual({
      ok: true,
      body: { worker_kind: "member", worker_ref: "ada" },
    });
  });

  it("control: an unknown kind or a missing worker is refused before any call", () => {
    expect(removeBody(new URLSearchParams({ worker_kind: "robot", worker_ref: "x" })).ok).toBe(
      false,
    );
    expect(removeBody(new URLSearchParams({ worker_kind: "account", worker_ref: " " })).ok).toBe(
      false,
    );
  });
});

describe("paging the waiting list", () => {
  it("reads one cursor from the console's query, and neither when both are there", () => {
    expect(waitingPageOf({ gauzy_after: "d|k" })).toEqual({ after: "d|k" });
    expect(waitingPageOf({ gauzy_before: ["d|k", "x"] })).toEqual({ before: "d|k" });
    expect(waitingPageOf({ gauzy_after: "a", gauzy_before: "b" })).toEqual({});
    expect(waitingPageOf({ gauzy_after: "" })).toEqual({});
    expect(waitingPageOf({})).toEqual({});
  });

  it("sends the API its own parameter names, encoded", () => {
    expect(waitingQuery({ after: "2026-11-01|ever-now:a b" })).toBe(
      "?attention_after=2026-11-01%7Cever-now%3Aa+b",
    );
    expect(waitingQuery({ before: "d|k" })).toBe("?attention_before=d%7Ck");
    expect(waitingQuery({})).toBe("");
  });

  it("links to the same page with the cursor replaced and every other parameter kept", () => {
    const href = waitingPageHref("/dashboard/workspace", "?w=ws-1&kind=agent&gauzy_after=old", {
      before: "d|k",
    });
    const url = new URL(href, "http://ever.test");
    expect(url.pathname).toBe("/dashboard/workspace");
    expect([...url.searchParams.entries()]).toEqual([
      ["w", "ws-1"],
      ["kind", "agent"],
      ["gauzy_before", "d|k"],
    ]);
    expect(url.hash).toBe("#gauzy");
    expect(waitingPageHref("/dashboard/settings", "", { after: "d|k" })).toBe(
      "/dashboard/settings?gauzy_after=d%7Ck#gauzy",
    );
  });

  it("names the first page the oldest and a later one by its share of the whole", () => {
    const counts = { needs_mapping: 100, parked: 10, blocked_by_existing_time: 10 };
    const attention = Array.from({ length: 50 }, () => ({}) as GauzyAttention);
    expect(
      waitingListLine({
        ...counts,
        attention,
        attention_page: { limit: 50, previous: null, next: "d|k" },
      }),
    ).toBe("The 50 oldest of 120, oldest first.");
    expect(
      waitingListLine({
        ...counts,
        attention,
        attention_page: { limit: 50, previous: "d|a", next: "d|z" },
      }),
    ).toBe("50 of 120, oldest first, continuing from the previous page.");
  });
});

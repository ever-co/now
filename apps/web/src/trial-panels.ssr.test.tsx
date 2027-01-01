// SPDX-License-Identifier: Apache-2.0
/**
 * The two trial lists as the server sends them to a browser with no script (spec 040 US3, US4).
 *
 * The browser suite stops where a card would be charged, so a trial that is paid, started or called
 * off is shown here, from the API's answer to the markup, with the control each side is given.
 */
import { Route, Router } from "@solidjs/router";
import { Window } from "happy-dom";
import { type JSX, Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// `@solidjs/start/http` pulls `server-only`, which this workspace does not install.
vi.mock("@solidjs/start/http", () => ({
  getCookie: (name: string) => (name === "ever_now_session" ? "sess-trials" : undefined),
  setCookie: () => {},
  deleteCookie: () => {},
  setHeader: () => {},
  getRequestEvent: () => undefined,
}));

import { cancelTrial } from "./server/trials";
import type { TrialApplication, TrialStatus } from "./trials/application";
import { TrialRequests } from "./trials/received";
import { SentTrials } from "./trials/sent";

const HOUR = 3_600_000;
const inHours = (hours: number) => new Date(Date.now() + hours * HOUR).toISOString();

const application = (status: TrialStatus, over: Partial<TrialApplication> = {}) => ({
  id: `app-${status}`,
  seller: "northwind",
  status,
  work_email: "ana@acme.example",
  company_key: "acme.example",
  free_mail: false,
  company: "Acme",
  website: null,
  repo_urls: [],
  tools: [],
  what_they_want_to_do: "Port <b>our</b> worker.",
  requested_members: null,
  hours: 2,
  proposed_start: inHours(30),
  scheduled_start: inHours(30),
  start_basis: "queue",
  fee: { amount_minor: 900, currency: "USD" },
  decide_by: inHours(100),
  pay_by: inHours(20),
  decline_reason: null,
  created_at: inHours(-5),
  ...over,
});

/** What the API answers the list with: the applications, or a status it fails with. */
let list: ReturnType<typeof application>[] | number = [];
let calls: { method: string; url: string }[] = [];

beforeEach(() => {
  calls = [];
  vi.stubGlobal("fetch", async (input: string | URL | Request, init?: RequestInit) => {
    calls.push({ method: init?.method ?? "GET", url: String(input) });
    const body =
      typeof list === "number"
        ? { code: "unavailable", detail: "unavailable: down", status: list }
        : { applications: list, next_before: null };
    return new Response(JSON.stringify(body), {
      status: typeof list === "number" ? list : 200,
      headers: { "content-type": "application/json" },
    });
  });
});

afterEach(() => vi.unstubAllGlobals());

async function render(view: () => JSX.Element): Promise<Document> {
  const event = {
    request: new Request("http://ever.test/dashboard"),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  const html = await provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <Suspense>
        <Router url="/dashboard">
          <Route path="/dashboard" component={view} />
        </Router>
      </Suspense>
    )),
  );
  const window = new Window();
  window.document.body.innerHTML = html;
  return window.document as unknown as Document;
}

const seller = (offered: boolean, canWrite = true) =>
  render(() => (
    <TrialRequests
      desk={{ kind: "seller", id: "northwind" }}
      offered={offered}
      canWrite={canWrite}
      pageHref={() => "/dashboard?view=sales"}
    />
  ));

const row = (document: Document, status: TrialStatus) =>
  document.querySelector(`[data-trial="app-${status}"]`);
const buttons = (node: Element | null) =>
  [...(node?.querySelectorAll("button") ?? [])].map((button) => button.textContent?.trim());

describe("the requests a seller received", () => {
  it("offers a cancel only on a paid trial that has not started", async () => {
    list = [
      application("applied"),
      application("approved"),
      application("paid"),
      application("started", { scheduled_start: inHours(-1) }),
      application("ended", { scheduled_start: inHours(-9) }),
    ];
    const page = await seller(true);
    expect(buttons(row(page, "applied"))).toEqual(["Approve", "Decline"]);
    expect(buttons(row(page, "approved"))).toEqual([]);
    expect(buttons(row(page, "paid"))).toEqual(["Cancel this trial"]);
    expect(row(page, "paid")?.textContent).toContain("The fee goes back to them");
    expect(buttons(row(page, "started"))).toEqual([]);
    expect(buttons(row(page, "ended"))).toEqual([]);

    const form = row(page, "paid")?.querySelector("form");
    expect(form?.getAttribute("method")).toBe("post");
    expect(form?.querySelector('[name="application"]')?.getAttribute("value")).toBe("app-paid");
  });

  it("gives a member who may not write no control at all", async () => {
    list = [application("applied"), application("paid")];
    const page = await seller(true, false);
    expect(page.querySelectorAll("[data-trial]")).toHaveLength(2);
    expect(buttons(page.body)).toEqual([]);
  });

  it("shows what a stranger wrote as text", async () => {
    list = [application("applied")];
    const page = await seller(true);
    expect(page.querySelector(".trial-wants b")).toBeNull();
    expect(page.querySelector(".trial-wants")?.textContent).toBe("Port <b>our</b> worker.");
  });

  it("is silent without an offer and a request, and says when it could not be read", async () => {
    list = [];
    expect((await seller(false)).querySelector("#trial-requests")).toBeNull();
    expect((await seller(true)).querySelector("#trial-requests")?.textContent).toContain(
      "Nobody has asked for a trial yet.",
    );
    list = 503;
    expect((await seller(false)).querySelector('[role="alert"]')?.textContent).toContain(
      "could not be loaded",
    );
  });

  it("cancels at the seller's own address, or at the workspace's", async () => {
    await cancelTrial({ kind: "seller", id: "northwind" }, "app-paid");
    await cancelTrial({ kind: "workspace", id: "ws-1" }, "app-paid");
    expect(calls.map(({ method, url }) => `${method} ${new URL(url).pathname}`)).toEqual([
      "POST /v1/sellers/northwind/trial-applications/app-paid/cancel",
      "POST /v1/seller-workspace/trial-applications/app-paid/cancel",
    ]);
  });
});

describe("the trials a person asked for", () => {
  it("offers the payment while the approval runs, and never after", async () => {
    list = [
      application("approved"),
      application("paid"),
      application("cancelled"),
      application("approved", { id: "app-late", pay_by: inHours(-1) }),
    ];
    const page = await render(() => <SentTrials />);
    expect(row(page, "approved")?.querySelector("[data-trial-pay]")?.getAttribute("href")).toBe(
      "/pay/trial?application=app-approved",
    );
    expect(page.querySelectorAll("[data-trial-pay]")).toHaveLength(1);
    expect(page.querySelector('[data-trial="app-late"]')?.getAttribute("data-trial-status")).toBe(
      "expired",
    );
  });

  it("leads to each day's hours only where the trial is hours to use", async () => {
    const pool = {
      trial: true,
      slot_id: "01JSLOT",
      status: "active",
      minutes_total: 120,
      used_minutes: 30,
      refunded_minutes: 0,
      remaining_minutes: 90,
      currency: "USD",
      price_minor: 0,
      buyer_fee_minor: 0,
      starts_at: inHours(-30),
      expires_at: inHours(690),
      closed_at: null,
      refunded_minor: 0,
      money_back: { state: "unavailable", code: "not_covered", why: "this is a trial" },
    } as const;
    list = [
      application("started", { id: "app-hours", valid_days: 30, pool }),
      application("started", { id: "app-block" }),
    ];
    const shown = await render(SentTrials);
    const hours = shown.querySelector('[data-trial="app-hours"]');
    expect(hours?.textContent).toContain("1 h 30 min of 2 h left");
    expect(hours?.querySelector("a[href*='/dashboard/hours']")?.getAttribute("href")).toBe(
      "/dashboard/hours?purchase=01JSLOT",
    );
    const block = shown.querySelector('[data-trial="app-block"]');
    expect(block?.querySelector("a[href*='/dashboard/hours']")).toBeNull();
  });

  it("is silent for somebody who never asked", async () => {
    list = [];
    expect((await render(() => <SentTrials />)).querySelector("#trials")).toBeNull();
  });
});

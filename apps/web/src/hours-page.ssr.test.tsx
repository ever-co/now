// SPDX-License-Identifier: Apache-2.0
/**
 * `/dashboard/hours` as the server sends it to a browser with no script (spec 039 FR-025): the ledger,
 * each day's hours with the seller's words as text, and the two requests only when they can be made.
 */
import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { Window } from "happy-dom";
import { Suspense } from "solid-js";
import { type RequestEvent, renderToStringAsync } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let session: string | undefined = "sess-hours";

// `@solidjs/start/http` pulls `server-only`, which this workspace does not install.
vi.mock("@solidjs/start/http", () => ({
  getCookie: (name: string) => (name === "ever_now_session" ? session : undefined),
  setCookie: () => {},
  deleteCookie: () => {},
  setHeader: () => {},
  getRequestEvent: () => undefined,
}));

const statuses: number[] = [];
vi.mock("@solidjs/start", () => ({
  HttpStatusCode: (props: { code: number }) => {
    statuses.push(props.code);
    return null;
  },
}));

import type { PurchaseUsage } from "./pools/hours";
import HoursPage from "./routes/dashboard/hours";

const SLOT = "01K0HOURS";
const inDays = (days: number) => new Date(Date.now() + days * 86_400_000).toISOString();

const usage = (over: Partial<PurchaseUsage> = {}): PurchaseUsage => ({
  slot_id: SLOT,
  seller: "atlas",
  status: "active",
  minutes_total: 600,
  used_minutes: 150,
  refunded_minutes: 0,
  remaining_minutes: 450,
  currency: "USD",
  price_minor: 29_000,
  buyer_fee_minor: 1_450,
  starts_at: inDays(-2),
  expires_at: inDays(88),
  closed_at: null,
  refunded_minor: 0,
  money_back: { state: "available", until: inDays(28) },
  days: [
    {
      billing_day: "2027-01-04",
      billing_tz: "UTC",
      minutes: 150,
      work_summary: "Moved the <b>queue</b> worker.",
    },
  ],
  can_report: true,
  ...over,
});

let answer: { status: number; body: unknown } = { status: 200, body: usage() };

beforeEach(() => {
  session = "sess-hours";
  statuses.length = 0;
  answer = { status: 200, body: usage() };
  vi.stubGlobal("fetch", async (input: string | URL | Request) => {
    const isAccount = String(input).endsWith("/v1/me");
    const reply = isAccount
      ? { status: 200, body: { id: "acc-ana", email: "ana@acme.example", handle: null } }
      : answer;
    return new Response(JSON.stringify(reply.body), {
      status: reply.status,
      headers: { "content-type": "application/json" },
    });
  });
});

afterEach(() => vi.unstubAllGlobals());

async function page(): Promise<Document> {
  const url = `/dashboard/hours?purchase=${SLOT}`;
  const event = {
    request: new Request(`http://ever.test${url}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  const html = await provideRequestEvent(event, () =>
    renderToStringAsync(() => (
      <MetaProvider>
        <Suspense>
          <Router url={url}>
            <Route path="/dashboard/hours" component={HoursPage} />
          </Router>
        </Suspense>
      </MetaProvider>
    )),
  );
  const window = new Window();
  window.document.body.innerHTML = html;
  return window.document as unknown as Document;
}

describe("a buyer's hours", () => {
  it("shows the ledger, each day in the seller's own words, and both requests", async () => {
    const shown = await page();
    expect(shown.querySelector("h1")?.textContent).toBe("Your hours with atlas");
    const facts = [...shown.querySelectorAll(".dash-facts .fact")].map((row) => row.textContent);
    expect(facts.slice(0, 3)).toEqual(["Bought10 h", "Used2 h 30 min", "Left7 h 30 min"]);
    const cells = [...shown.querySelectorAll("tbody td")].map((cell) => cell.textContent);
    expect(cells).toEqual(["2027-01-04", "2 h 30 min", "Moved the <b>queue</b> worker."]);
    expect(shown.querySelector("tbody b")).toBeNull();

    const back = shown.querySelector("[data-money-back] form");
    expect(back?.getAttribute("method")).toBe("post");
    expect(back?.querySelector('[name="slot"]')?.getAttribute("value")).toBe(SLOT);
    const report = shown.querySelector("[data-report-hours] form");
    expect(report?.querySelector('[name="buyer"]')?.getAttribute("value")).toBe("acc-ana");
  });

  it("offers neither request when the API says neither can be made", async () => {
    const body = usage({
      can_report: false,
      money_back: { state: "asked", asked_at: inDays(-0.01), decided_by: inDays(0.03) },
    });
    answer = { status: 200, body };
    const shown = await page();
    expect(shown.querySelector("[data-money-back]")?.textContent).toContain("You asked for");
    expect(shown.querySelectorAll("form")).toHaveLength(0);
  });

  it("says that no day was counted yet rather than showing an empty table", async () => {
    answer = { status: 200, body: usage({ days: [] }) };
    const shown = await page();
    expect(shown.querySelector("table")).toBeNull();
    expect(shown.body.textContent).toContain("No day has been counted yet");
  });

  it("answers 404 for somebody else's purchase, and says when one is a block", async () => {
    answer = {
      status: 404,
      body: {
        code: "unknown_purchase",
        detail: "unknown_purchase: you bought nothing with that id",
        status: 404,
      },
    };
    expect((await page()).body.textContent).toContain("You have no purchase at this address");
    expect(statuses).toContain(404);
    answer = {
      status: 422,
      body: { code: "not_a_pool", detail: "not_a_pool: a block", status: 422 },
    };
    expect((await page()).body.textContent).toContain("one block of time");
  });

  it("does not say a purchase is missing when the API could not be asked", async () => {
    const problem = { code: "upstream", detail: "upstream: postgres", status: 503 };
    answer = { status: 503, body: problem };
    const text = (await page()).body.textContent;
    expect(text).toContain("could not be loaded");
    expect(text).not.toContain("You have no purchase");
    expect(statuses).toContain(503);
  });

  it("asks a visitor to sign in, and brings them back here", async () => {
    session = undefined;
    const shown = await page();
    expect(statuses).toContain(401);
    const link = shown.querySelector('a[href^="/login"]')?.getAttribute("href");
    expect(link).toBe(`/login?next=${encodeURIComponent(`/dashboard/hours?purchase=${SLOT}`)}`);
  });
});

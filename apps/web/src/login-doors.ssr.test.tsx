// SPDX-License-Identifier: Apache-2.0
/**
 * `/login` renders the doors the deployment offers (spec 044): Ever ID first, the e-mail link
 * second, either alone — and exactly today's page when Ever ID is not offered.
 */

import { MetaProvider } from "@solidjs/meta";
import { Route, Router } from "@solidjs/router";
import { type RequestEvent, renderToString } from "solid-js/web";
import { provideRequestEvent } from "solid-js/web/storage";
import { beforeEach, describe, expect, it, vi } from "vitest";

const { doors } = vi.hoisted(() => ({ doors: { everId: false, email: true } }));

vi.mock("@solidjs/start/http", () => ({
  getCookie: () => undefined,
  setCookie: () => {},
  deleteCookie: () => {},
  setHeader: () => {},
  getRequestEvent: () => undefined,
}));
vi.mock("~/sign-in-doors", async (importOriginal) => {
  const original = await importOriginal<typeof import("~/sign-in-doors")>();
  return {
    ...original,
    useSignInDoors: () => ({ everId: () => doors.everId, email: () => doors.email }),
  };
});

import LoginPage from "./routes/login/index";

function render(url: string): string {
  const event = {
    request: new Request(`http://ever.test${url}`),
    response: { status: 200, headers: new Headers() },
    locals: {},
  } as unknown as RequestEvent;
  return provideRequestEvent(event, () =>
    renderToString(() => (
      <MetaProvider>
        <Router url={url}>
          <Route path="/login" component={LoginPage} />
        </Router>
      </MetaProvider>
    )),
  );
}

beforeEach(() => {
  doors.everId = false;
  doors.email = true;
});

describe("/login doors", () => {
  it("without Ever ID is today's page: the e-mail form and no button", () => {
    const html = render("/login");
    expect(html).toContain("Send my sign-in link");
    expect(html).not.toContain("Sign in with Ever ID");
    expect(html).toContain("One door, no passwords");
  });

  it("with both, offers Ever ID first and the e-mail link below it", () => {
    doors.everId = true;
    const html = render("/login?next=%2Fdashboard%2Flistings");
    const button = html.indexOf("Sign in with Ever ID");
    const form = html.indexOf("Send my sign-in link");
    expect(button).toBeGreaterThan(-1);
    expect(form).toBeGreaterThan(button);
    expect(html).toContain("or use an e-mail link");
    // A plain link the router leaves alone, carrying the allowlisted destination.
    expect(html).toMatch(
      /<a[^>]*href="\/login\/ever-id\?next=%2Fdashboard%2Flistings"[^>]*rel="external"|<a[^>]*rel="external"[^>]*href="\/login\/ever-id\?next=%2Fdashboard%2Flistings"/,
    );
  });

  it("never carries a destination the allowlist refuses", () => {
    doors.everId = true;
    const html = render("/login?next=https%3A%2F%2Fevil.example");
    expect(html).toContain('href="/login/ever-id"');
    expect(html).not.toContain("evil.example");
  });

  it("with the e-mail door closed, shows Ever ID alone", () => {
    doors.everId = true;
    doors.email = false;
    const html = render("/login");
    expect(html).toContain("Sign in with Ever ID");
    expect(html).not.toContain("Send my sign-in link");
    expect(html).not.toContain("or use an e-mail link");
  });
});

// SPDX-License-Identifier: Apache-2.0
import { describe, expect, it } from "vitest";

// @ts-expect-error — plain ESM beside `serve.mjs`, which is the only runtime that imports it.
import { allowStateChange } from "../origin-guard.mjs";

/**
 * The cross-site guard, at the level it actually decides.
 *
 * Every one of these is written the way the attack arrives: a real header set, on a real path,
 * with the same-origin twin beside it. An assertion that only ever sees the refused shape cannot
 * tell "refused correctly" from "refuses everything", which on this file would take the whole desk
 * down without a single test going red.
 */

type Req = { method: string; headers: Record<string, string> };

const req = (method: string, headers: Record<string, string> = {}): Req => ({
  method,
  headers: { host: "now-admin.ever.co", ...headers },
});

describe("the desk refuses a state change it cannot attribute to its own origin", () => {
  it("refuses a POST from a sibling subdomain, which SameSite=Strict lets through", () => {
    // `evil.ever.co` is the same SITE as `now-admin.ever.co`, so the staff cookie rides along. This
    // is the whole reason the guard exists.
    const forged = allowStateChange(
      req("POST", { origin: "https://evil.ever.co", "sec-fetch-site": "same-site" }),
      "/_server",
    );
    expect(forged.ok).toBe(false);
    expect(forged.why).toContain("same-site");

    // The control, same shape, same path: the desk's own form still works. Without it this file
    // would pass just as happily against a guard that refused every request on the origin.
    const genuine = allowStateChange(
      req("POST", { origin: "https://now-admin.ever.co", "sec-fetch-site": "same-origin" }),
      "/_server",
    );
    expect(genuine.ok).toBe(true);
  });

  it("refuses an unrelated origin, and does not need Sec-Fetch-Site to do it", () => {
    expect(allowStateChange(req("POST", { origin: "https://evil.test" }), "/_server").ok).toBe(
      false,
    );
    // Control: the header the browser sends for the desk's own form, with no Sec-Fetch-Site.
    expect(
      allowStateChange(req("POST", { origin: "https://now-admin.ever.co" }), "/_server").ok,
    ).toBe(true);
  });

  it("compares the HOST, so TLS terminating at the ingress does not refuse every real request", () => {
    // The process sees `http://` internally while the browser used `https://`. Comparing full
    // origins would refuse the entire desk in production and pass every test on a laptop.
    expect(
      allowStateChange(req("POST", { origin: "https://now-admin.ever.co" }), "/scopes").ok,
    ).toBe(true);
    // Control: a different host on the same scheme is still refused, so the loosening above is
    // about the scheme and nothing else.
    expect(
      allowStateChange(req("POST", { origin: "https://now-admin.ever.co.evil.test" }), "/scopes")
        .ok,
    ).toBe(false);
  });

  it("lets a header-less caller reach the API proxy, and not the desk", () => {
    // An agent presenting `Authorization: Bearer` has no Origin and is not a CSRF vector — there
    // is no ambient credential for a third party to ride.
    expect(allowStateChange(req("POST"), "/v1/staff/moderation").ok).toBe(true);
    // Nothing but a browser posts a form to a page, and a browser always sends one of the two.
    const desk = allowStateChange(req("POST"), "/_server");
    expect(desk.ok).toBe(false);
    expect(desk.why).toContain("no origin");
  });

  it("refuses a cross-origin write to the proxy too, which axum's JSON extractor would not see", () => {
    expect(
      allowStateChange(req("POST", { origin: "https://evil.ever.co" }), "/v1/staff/scopes").ok,
    ).toBe(false);
  });

  it("never blocks a read", () => {
    for (const method of ["GET", "HEAD", "OPTIONS"]) {
      expect(
        allowStateChange(req(method, { origin: "https://evil.test" }), "/moderation").ok,
        `${method} is safe by definition`,
      ).toBe(true);
    }
    // The control that keeps the loop above honest: the same origin on an UNSAFE method is
    // refused, so "never blocks a read" is about the method rather than about a guard that is off.
    expect(allowStateChange(req("POST", { origin: "https://evil.test" }), "/moderation").ok).toBe(
      false,
    );
  });

  it("treats an opaque origin as untrusted", () => {
    // A sandboxed iframe or a redirected form posts `Origin: null`. It is not this origin.
    expect(allowStateChange(req("POST", { origin: "null" }), "/_server").ok).toBe(false);
    expect(allowStateChange(req("POST", { origin: "not a url" }), "/_server").ok).toBe(false);
  });
});

describe("server functions run only for this desk's own calls", () => {
  // SolidStart runs a server function for a GET to `/_server?id=…&args=…`, so "GET is safe" let a
  // link run any desk action. But `@solidjs/router`'s query() sends the desk's own READS as GETs, so
  // a GET runs only with SolidStart's `X-Server-Id` header — which no navigation can carry — and not
  // marked cross-site. Each refusal is paired with the desk's own call, which must pass.
  it("refuses a link opened as a GET or HEAD, from any site", () => {
    for (const method of ["GET", "HEAD"]) {
      for (const site of ["cross-site", "same-site", "same-origin", "none"]) {
        expect(
          allowStateChange(req(method, { "sec-fetch-site": site }), "/_server").ok,
          `${method} ${site}`,
        ).toBe(false);
      }
    }
    expect(allowStateChange(req("GET", {}), "/_server/abc").ok).toBe(false);
  });

  it("refuses a GET with the header that the browser marks cross-site, and any other method", () => {
    expect(
      allowStateChange(
        req("GET", { "x-server-id": "abc", "sec-fetch-site": "cross-site" }),
        "/_server",
      ).ok,
    ).toBe(false);
    for (const method of ["OPTIONS", "PUT", "DELETE"]) {
      expect(
        allowStateChange(
          req(method, { "x-server-id": "abc", "sec-fetch-site": "same-origin" }),
          "/_server",
        ).ok,
        method,
      ).toBe(false);
    }
  });

  it("control: the desk's own read and POST pass, and a GET to a page is still exempt", () => {
    expect(
      allowStateChange(
        req("GET", { "x-server-id": "abc", "sec-fetch-site": "same-origin" }),
        "/_server",
      ).ok,
    ).toBe(true);
    expect(allowStateChange(req("GET", { "x-server-id": "abc" }), "/_server").ok).toBe(true);
    expect(allowStateChange(req("POST", { "sec-fetch-site": "same-origin" }), "/_server").ok).toBe(
      true,
    );
    expect(allowStateChange(req("GET", { "sec-fetch-site": "cross-site" }), "/disputes").ok).toBe(
      true,
    );
    expect(allowStateChange(req("GET", {}), "/_serve").ok).toBe(true);
  });

  it("refuses every spelling SolidStart routes to a server function", () => {
    for (const path of ["/_serverx", "/_serverless", "/_server.js", "/_server%2F", "/_server;x"]) {
      expect(allowStateChange(req("GET", { "sec-fetch-site": "cross-site" }), path).ok, path).toBe(
        false,
      );
    }
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * The server-function guard: a link opened as a GET to `/_server?id=…&args=…` ran any console action
 * with the attacker's arguments (the session cookie is `SameSite=Lax`, which a top-level navigation
 * carries), while the router's own reads are GETs to the same path. Every refusal below is paired with the same request made the way this app makes it,
 * which must pass — a guard that refused everything would also turn these tests green.
 */

import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { apiProxyRefusal, isServerFnPath, serverFnRefusal } from "../server-fn-guard.mjs";

const SITE = "https://now-dev.ever.co";
const call = (over: Partial<Parameters<typeof serverFnRefusal>[0]>) =>
  serverFnRefusal({ method: "POST", pathname: "/_server", ...over }, [SITE]);

describe("serverFnRefusal", () => {
  it("lets this app's own calls through", () => {
    // A server-function READ: `@solidjs/router`'s query() sends these as GET, from the page's own
    // script, always with SolidStart's `X-Server-Id` header.
    expect(call({ method: "GET", serverId: "abc123", secFetchSite: "same-origin" })).toBeNull();
    expect(call({ method: "GET", serverId: "abc123" })).toBeNull();
    // A mutation from the client, and a form posted with JavaScript off (a navigation, no header).
    expect(call({ serverId: "abc123", secFetchSite: "same-origin", origin: SITE })).toBeNull();
    expect(call({ secFetchSite: "same-origin", origin: SITE })).toBeNull();
    // A browser that sends no Fetch Metadata but the site's own Origin (an older engine).
    expect(call({ origin: SITE })).toBeNull();
    expect(call({ origin: `${SITE}/` })).toBeNull();
  });

  it("refuses a link opened as a GET — from another site or from this one", () => {
    expect(call({ method: "GET", secFetchSite: "cross-site" })).toMatch(/never opened as a link/);
    // A same-origin navigation: a link a seller planted on this very site.
    expect(call({ method: "GET", secFetchSite: "same-origin" })).toMatch(/never opened as a link/);
    expect(call({ method: "GET" })).toMatch(/never opened as a link/);
    expect(call({ method: "HEAD", secFetchSite: "same-origin" })).toMatch(/never opened as a link/);
    expect(call({ method: "GET", serverId: "  " })).toMatch(/never opened as a link/);
    // Control: the same GET with SolidStart's header passes (above).
  });

  it("refuses a GET carrying the header from another site (a CORS-approved script cannot exist, but a browser saying cross-site is believed)", () => {
    expect(call({ method: "GET", serverId: "abc123", secFetchSite: "cross-site" })).toMatch(
      /from this site/,
    );
    expect(call({ method: "GET", serverId: "abc123", secFetchSite: "same-site" })).toMatch(
      /from this site/,
    );
  });

  it("refuses any other method", () => {
    for (const method of ["PUT", "PATCH", "DELETE", "OPTIONS"]) {
      expect(call({ method, serverId: "abc123", secFetchSite: "same-origin" }), method).toMatch(
        /GET or POST/,
      );
    }
  });

  it("refuses a POST another site's page made", () => {
    expect(call({ secFetchSite: "cross-site", origin: "https://evil.example" })).toMatch(
      /from this site/,
    );
    expect(call({ secFetchSite: "same-site", origin: "https://other.ever.co" })).toMatch(
      /from this site/,
    );
    expect(call({ secFetchSite: "none" })).toMatch(/from this site/);
    // Fetch Metadata wins over a forged-looking Origin in either direction.
    expect(call({ secFetchSite: "cross-site", origin: SITE })).toMatch(/from this site/);
    expect(call({ origin: "https://evil.example" })).toMatch(/from this site/);
    expect(call({ origin: "https://now-dev.ever.co.evil.example" })).toMatch(/from this site/);
    expect(call({ origin: "http://now-dev.ever.co" })).toMatch(/from this site/);
  });

  it("refuses a POST that says nothing about where it came from", () => {
    expect(call({})).toMatch(/must say where it came from/);
    expect(call({ origin: "null" })).toMatch(/from this site/);
  });

  it("guards every path SolidStart routes to a server function, and nothing else", () => {
    expect(serverFnRefusal({ method: "GET", pathname: "/dashboard" }, [SITE])).toBeNull();
    // SolidStart routes ANY path starting with `/_server` to the server-function handler, so the
    // guard must too: these spellings got past an earlier version of this guard.
    for (const path of [
      "/_serverx",
      "/_serverless",
      "/_server_",
      "/_server.",
      "/_server;x",
      "/_server%3F",
      "/_server%2F",
      "/_server.js",
    ]) {
      expect(serverFnRefusal({ method: "GET", pathname: path }, [SITE]), path).toMatch(
        /never opened as a link/,
      );
    }
    expect(serverFnRefusal({ method: "GET", pathname: "/_serve" }, [SITE])).toBeNull();
    expect(serverFnRefusal({ method: "GET", pathname: "/x/_server" }, [SITE])).toBeNull();
    expect(isServerFnPath("/_server")).toBe(true);
    expect(isServerFnPath("/_server/abc")).toBe(true);
    expect(isServerFnPath("/_serverx")).toBe(true);
    expect(isServerFnPath("/_SERVER")).toBe(false);
  });
});

describe("apiProxyRefusal (the /v1 proxy turns the session cookie into the API's credential)", () => {
  const proxy = (over: Partial<Parameters<typeof apiProxyRefusal>[0]>) =>
    apiProxyRefusal({ method: "POST", hasSessionCookie: true, ...over }, [SITE]);

  it("refuses a signed-in change another page made — a sibling *.ever.co host is same-SITE", () => {
    expect(proxy({ secFetchSite: "same-site", origin: "https://other.ever.co" })).toMatch(
      /from this site/,
    );
    expect(proxy({ secFetchSite: "cross-site", origin: "https://evil.example" })).toMatch(
      /from this site/,
    );
    expect(proxy({ method: "DELETE", secFetchSite: "same-site" })).toMatch(/from this site/);
    expect(proxy({ origin: "https://other.ever.co" })).toMatch(/from this site/);
  });

  it("control: this site's own bid, every read, and requests with no ambient cookie pass", () => {
    expect(proxy({ secFetchSite: "same-origin", origin: SITE })).toBeNull();
    expect(proxy({ origin: SITE })).toBeNull();
    expect(proxy({ method: "GET", secFetchSite: "cross-site" })).toBeNull();
    // An agent with `Authorization` and no cookie, from anywhere.
    expect(proxy({ hasSessionCookie: false, secFetchSite: "cross-site" })).toBeNull();
    // A client that sends neither Fetch Metadata nor Origin is not a browser riding a cookie.
    expect(proxy({})).toBeNull();
  });
});

describe("both servers apply it before SolidStart", () => {
  const read = (path: string) => readFileSync(new URL(path, import.meta.url), "utf8");

  it("serve.mjs refuses before handing the request to the SSR handler", () => {
    const serve = read("../serve.mjs");
    const guard = serve.indexOf("serverFnRefusal(");
    const handoff = serve.indexOf("const response = await handler(\n      new Request(url");
    expect(guard).toBeGreaterThan(0);
    expect(handoff).toBeGreaterThan(guard);
  });

  it("the /v1 proxy refuses before it reads the session cookie", () => {
    const serve = read("../serve.mjs");
    const proxy = serve.indexOf("async function proxyToApi(");
    const guard = serve.indexOf("apiProxyRefusal(", proxy);
    const cookie = serve.indexOf("const sessionCookie =", proxy);
    expect(guard).toBeGreaterThan(proxy);
    expect(cookie).toBeGreaterThan(guard);
  });

  it("vite dev installs the same guard as a middleware", () => {
    expect(read("../vite.config.ts")).toMatch(/serverFnRefusal\(/);
  });
});

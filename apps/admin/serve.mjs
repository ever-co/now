// SPDX-License-Identifier: Apache-2.0
/**
 * Production server for the built admin app — `apps/web/serve.mjs`'s shape, with the differences
 * D26 requires.
 *
 * SolidStart 2 emits a request handler, not a standalone server, so this is the smallest correct
 * thing that serves one: static assets from the client build, everything else through SSR, with
 * `/v1` proxied to the API.
 *
 * # Four things this file does that the web server does not
 *
 * 1. **`X-Robots-Tag: noindex, nofollow` on EVERY response**, set before routing so static files,
 *    proxied API responses, redirects and the SSR fallback all carry it. A separate origin is not
 *    a secret origin; `public/robots.txt` says the same thing to a crawler that asks first.
 * 2. **Its own cookie name**, `ever_now_admin_session`. The origins are already separate, so this is
 *    belt-and-braces — but it also means a copied cookie jar cannot confuse the two sessions, and
 *    a public-origin token pasted here would be refused by the API anyway (`session.audience`).
 * 3. **No markdown projection, no root-handle namespace, no tag canonicalisation.** Those exist on
 *    `now.ever.co` for crawlers and agents. Nothing here is for either.
 * 4. **The hydration runtime is never stripped.** `apps/web` drops it on public routes to buy
 *    first paint on a cold mobile visit; the admin has no cold visitors and no crawler budget, so
 *    the bytes cost nothing that matters. Every mutation is still a real `<form>` action, so the
 *    desk keeps working when the bundle does not — the discipline survives its original reason.
 * 5. **A cross-site request cannot change state.** `SameSite=Strict` is scoped to the SITE, so
 *    every `*.ever.co` sibling is same-site and its forms carry the staff cookie; SolidStart
 *    checks nothing. `origin-guard.mjs` is the check — see its module doc for the whole reason.
 */

import { createReadStream, existsSync, statSync } from "node:fs";
import { createServer } from "node:http";
import { extname, join, resolve, sep } from "node:path";
import app from "./dist/server/entry-server.js";
import { allowStateChange, ORIGIN_REFUSAL } from "./origin-guard.mjs";

// SolidStart 2 exports an object with a web-standard `fetch` method, not a bare function.
const handler = app.fetch.bind(app);

const CLIENT = join(import.meta.dirname, "dist", "client");
const PORT = Number(process.env.PORT ?? 3000);

/** Where the API lives. Everything under `/v1` is relayed there, credential and all. */
const API = (process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080").replace(/\/$/, "");

/** The browser credential for this origin. Deliberately not `ever_now_session` — see the module doc. */
const COOKIE = "ever_now_admin_session";

const TYPES = {
  ".js": "text/javascript; charset=utf-8",
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".svg": "image/svg+xml",
  ".ico": "image/x-icon",
  ".txt": "text/plain; charset=utf-8",
  ".woff2": "font/woff2",
};

/**
 * The origin-wide boundary: never framed, never indexed.
 *
 * Set before routing so every path inherits it — a routed response may strengthen its CSP but
 * cannot accidentally omit these. `setHeader` merges with a later `writeHead`.
 */
function originHeaders(res) {
  res.setHeader("x-frame-options", "DENY");
  res.setHeader("content-security-policy", "frame-ancestors 'none'");
  // Belt and braces with robots.txt: a crawler that never fetched robots.txt still sees this, and
  // a page that leaked into an index is a page whose URLs are public knowledge.
  res.setHeader("x-robots-tag", "noindex, nofollow");
  // Nothing here is cacheable by anything in front of it. Every page is per-session by
  // construction, and a shared cache holding one staff member's queue is the failure this header
  // exists to prevent.
  res.setHeader("cache-control", "no-store");
}

/** Serves a file from the client build, or returns false if there is none. */
function serveStatic(pathname, res) {
  // Resolve, then check containment. Filtering ".." out of a string is only as good as the
  // encodings the filter anticipated; containment is a property of the resolved path.
  const file = resolve(CLIENT, `.${pathname}`);
  if (!file.startsWith(CLIENT + sep) || !existsSync(file) || !statSync(file).isFile()) return false;

  const type = TYPES[extname(file)] ?? "application/octet-stream";
  const immutable = file.includes("_build");
  res.writeHead(200, {
    "content-type": type,
    // Hashed build assets are immutable by name; nothing else here may be held at all.
    "cache-control": immutable ? "public, max-age=31536000, immutable" : "no-store",
  });
  createReadStream(file).pipe(res);
  return true;
}

/**
 * Relays a request to the API, carrying the credential across as the header the API reads.
 *
 * The API never speaks cookies — agents present the same token as `Authorization: Bearer`, and one
 * credential shape serves both callers — so this hop is where the browser's cookie becomes
 * `x-ever-now-session`. The header allowlist is what stops a client smuggling its own
 * `x-ever-now-session` past the cookie.
 */
async function proxyToApi(url, req, res) {
  const headers = { accept: req.headers.accept ?? "*/*" };
  if (req.headers["content-type"]) headers["content-type"] = req.headers["content-type"];
  const sessionCookie = new RegExp(`(?:^|;\\s*)${COOKIE}=([^;]+)`).exec(req.headers.cookie ?? "");
  if (sessionCookie) headers["x-ever-now-session"] = sessionCookie[1];

  let body;
  if (req.method !== "GET" && req.method !== "HEAD") {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    body = Buffer.concat(chunks);
  }

  // `manual`: a proxy RELAYS redirects, it does not take them.
  const upstream = await fetch(`${API}${url.pathname}${url.search}`, {
    method: req.method,
    headers,
    body,
    redirect: "manual",
  });

  res.writeHead(upstream.status, Object.fromEntries(upstream.headers));
  if (!upstream.body) return res.end();
  const reader = upstream.body.getReader();
  res.on("close", () => reader.cancel().catch(() => {}));
  for (;;) {
    const { done, value } = await reader.read();
    if (done) break;
    res.write(value);
  }
  res.end();
}

createServer(async (req, res) => {
  originHeaders(res);
  try {
    const url = new URL(req.url ?? "/", `http://${req.headers.host ?? "localhost"}`);

    // Liveness, before anything that could touch the API or the SSR handler. A probe that
    // depended on either would turn a slow upstream into a restart loop, which is how a
    // degradation becomes an outage. It answers plain text and says nothing about the deployment.
    if (url.pathname === "/healthz") {
      res.writeHead(200, { "content-type": "text/plain; charset=utf-8" });
      return res.end("ok");
    }

    // Before ANY handler that could act: a state-changing request must prove it came from this
    // origin. Placed here rather than inside a route so there is one gate and no route can be
    // added without it — which is how the desk grew twelve gated actions and zero origin checks.
    const allowed = allowStateChange(req, url.pathname);
    if (!allowed.ok) {
      console.warn(`refused a cross-site ${req.method} to ${url.pathname}: ${allowed.why}`);
      res.writeHead(403, { "content-type": "text/plain; charset=utf-8" });
      return res.end(ORIGIN_REFUSAL);
    }

    if (serveStatic(url.pathname, res)) return;

    // Before the SSR handler: the API's routes are not this app's routes, and falling through
    // would answer them with a page instead of JSON.
    if (url.pathname.startsWith("/v1/")) return await proxyToApi(url, req, res);

    // The BODY must ride along, or every server-function POST — which is every mutation on this
    // desk — arrives empty behind this server while working under `vite dev`. `duplex: "half"` is
    // what undici requires for a streamed request body.
    const body = req.method === "GET" || req.method === "HEAD" ? undefined : req;
    const response = await handler(
      new Request(url, { method: req.method, headers: req.headers, body, duplex: "half" }),
    );
    res.writeHead(response.status, Object.fromEntries(response.headers));
    if (response.body) {
      const reader = response.body.getReader();
      for (;;) {
        const { done, value } = await reader.read();
        if (done) break;
        res.write(value);
      }
    }
    res.end();
  } catch (error) {
    // A 500 with the reason logged, never a hang: a request that never answers is worse to
    // diagnose than one that fails. The reason stays in the log — an error string is written for
    // us and leaks whatever the throwing code interpolated.
    console.error("request failed:", error);
    res.writeHead(500, { "content-type": "text/plain" });
    res.end("internal error");
  }
}).listen(PORT, () => console.log(`admin on http://127.0.0.1:${PORT}`));

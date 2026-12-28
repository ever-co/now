// SPDX-License-Identifier: Apache-2.0
/**
 * Who may call a server function: this site's own page, never a link to it.
 *
 * SolidStart answers `/_server?id=…&args=…` for ANY method. A GET there decodes `args` and runs the
 * function, so a link — on another site, or one a seller planted on this one — opened by a signed-in
 * owner, whose `SameSite=Lax` session cookie travels on a top-level navigation, ran any console
 * action with the attacker's arguments: connect the workspace's Gauzy feed to the attacker's Gauzy,
 * disconnect it, change a listing. `SameSite=Lax` was never the guard it was taken for; this is.
 *
 * GET cannot simply be refused: `@solidjs/router`'s `query()` sends every server-function READ as a
 * GET (`dist/data/query.js`: "prioritize GET for server functions"), so the page's own data loads
 * are GETs to the same path. What separates them from a link is HOW they are made: SolidStart's
 * client always sets `X-Server-Id` (`dist/fns/client.js`), a custom header that no navigation, link,
 * image or form can carry, and that a script on another origin can only add by passing a CORS
 * preflight this server never answers. So, checked before the request reaches SolidStart (by
 * `serve.mjs` in production and by the `vite dev` middleware in `vite.config.ts`, alike):
 * - **GET / HEAD** run only with `X-Server-Id` present — a fetch by this site's own script — and,
 *   when the browser sends Fetch Metadata, `Sec-Fetch-Site: same-origin`;
 * - **POST** (the client's calls, and the forms that work with JavaScript off, which are
 *   navigations and carry no custom header) runs only when the browser vouches for the origin:
 *   `Sec-Fetch-Site: same-origin`, or — with no Fetch Metadata — an `Origin` equal to the site's
 *   own. A POST carrying neither is refused: a browser always sends at least `Origin` on a POST;
 * - any other method is refused.
 *
 * Pure, so it is unit-tested; the two servers only translate their request into these facts.
 */

/** The path every server function is served under. */
export const SERVER_FN_PATH = "/_server";

/**
 * Whether `pathname` is a server-function call — SolidStart's OWN rule, a bare prefix match
 * (`@solidjs/start` 2.0.4 `dist/server/handler.js`: `pathname.startsWith("/_server")`), so
 * `/_serverx`, `/_server.js` and `/_server%2F` are server-function calls too. A guard that matched
 * only `/_server` and `/_server/…` let `GET /_serverx?id=…&args=…` straight past it (found by the
 * review of this fix). Never narrower than the framework's rule.
 */
export function isServerFnPath(pathname) {
  return pathname.startsWith(SERVER_FN_PATH);
}

const NOT_FROM_HERE = "a server function is only ever called from this site";

/**
 * `null` when the call may proceed, else the reason it is refused (for the 403 body and the log —
 * never echoing a header value back).
 *
 * @param {{ method: string, pathname: string, secFetchSite?: string | null, origin?: string | null, serverId?: string | null }} request
 *   `serverId` is the `X-Server-Id` header, which only SolidStart's client sets
 * @param {readonly string[]} allowedOrigins origins this site answers on, e.g. `[siteOrigin()]`
 */
export function serverFnRefusal(request, allowedOrigins) {
  if (!isServerFnPath(request.pathname)) return null;
  const method = request.method.toUpperCase();
  const site = request.secFetchSite?.trim().toLowerCase() || null;
  if (method === "GET" || method === "HEAD") {
    // A read the page's own script made. A navigation to this URL — any link, from anywhere — has
    // no way to carry the header.
    if (!request.serverId?.trim()) return "a server function is never opened as a link";
    return site && site !== "same-origin" ? NOT_FROM_HERE : null;
  }
  if (method !== "POST") return "a server function is only ever called with GET or POST";
  if (site) return site === "same-origin" ? null : NOT_FROM_HERE;
  const origin = request.origin?.trim();
  if (!origin) return "a server function call must say where it came from";
  return allowedOrigins.some((candidate) => sameOrigin(candidate, origin)) ? null : NOT_FROM_HERE;
}

/**
 * The same question for the `/v1/*` proxy, which turns the browser's `SameSite=Lax` session cookie
 * into the API's `x-ever-now-session` for every method. A POST from a page on a sibling `*.ever.co`
 * host is same-SITE, so the cookie rides it, and the API would act as the signed-in visitor. A
 * state-changing request that carries the session cookie therefore runs only when the browser
 * vouches for the origin, as a server-function POST does. Nothing else changes: reads, requests
 * without the cookie (agents send `Authorization`), and clients that send neither Fetch Metadata nor
 * `Origin` pass as before — none of them carries an ambient credential a third party could ride.
 *
 * @param {{ method: string, secFetchSite?: string | null, origin?: string | null, hasSessionCookie: boolean }} request
 * @param {readonly string[]} allowedOrigins
 */
export function apiProxyRefusal(request, allowedOrigins) {
  const method = request.method.toUpperCase();
  if (method === "GET" || method === "HEAD" || method === "OPTIONS") return null;
  if (!request.hasSessionCookie) return null;
  const site = request.secFetchSite?.trim().toLowerCase() || null;
  if (site)
    return site === "same-origin" ? null : "a signed-in change is only ever made from this site";
  const origin = request.origin?.trim();
  if (!origin) return null;
  return allowedOrigins.some((candidate) => sameOrigin(candidate, origin))
    ? null
    : "a signed-in change is only ever made from this site";
}

function sameOrigin(a, b) {
  try {
    return new URL(a).origin === new URL(b).origin;
  } catch {
    return false;
  }
}

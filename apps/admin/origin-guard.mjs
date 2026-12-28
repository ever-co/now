// SPDX-License-Identifier: Apache-2.0
/**
 * The cross-site request guard for the staff desk.
 *
 * # Why `SameSite=Strict` was not enough
 *
 * The admin session cookie is `httpOnly` and `SameSite=Strict` (`src/server/session.ts`), and that
 * reads like a CSRF defence until you notice what "site" means: SameSite is scoped to the
 * registrable domain, **not** the origin. `now.ever.co`, other Ever sites and every provisioned
 * `*.ever.co` subdomain are the same *site* as `now-admin.ever.co`, so a form posted from any of them
 * carries the staff cookie. Every mutation on this desk is a native `<form method="post">`, which is
 * exactly the request a cross-site form can forge — and SolidStart does not check the origin of a
 * server-function call. A granted capability, an account suspension, a payout promotion or a
 * one-request 2FA re-enrolment (which supersedes all ten recovery codes) could be driven from
 * another page while the audit row named the victim as the actor.
 *
 * # The rule
 *
 * A state-changing request must prove it came from THIS origin. Two proofs are accepted, because
 * they fail independently:
 *
 *  - `Sec-Fetch-Site: same-origin` — sent by every current browser, computed by the browser itself,
 *    and unforgeable from script. `same-site` is deliberately REFUSED: that is the sibling-subdomain
 *    case above, and accepting it would rebuild the hole SameSite already leaves.
 *  - an `Origin` whose host matches the host this request was addressed to. The comparison is on
 *    HOST rather than on the full origin because TLS terminates at the ingress: the scheme this
 *    process sees is not the scheme the browser used, and comparing it would refuse every real
 *    request behind the proxy while accepting nothing extra.
 *
 * A browser always sends `Origin` on a cross-origin POST, so an attacker cannot get past this by
 * omitting the header — omitting it is only possible for a non-browser client.
 *
 * # Why `/v1` is judged differently
 *
 * The proxy relays to the API, which agents also call directly with `Authorization: Bearer`. Such a
 * caller has no `Origin` at all and is not a CSRF vector — there is no ambient credential for a
 * third party to ride. So on `/v1` a MISMATCH is refused and an ABSENCE is allowed. On the SSR and
 * server-function surface an absence is refused too: nothing but a browser has business posting a
 * form to a page.
 */

/** Methods that can change state. `GET`/`HEAD`/`OPTIONS` are exempt by definition. */
const SAFE = new Set(["GET", "HEAD", "OPTIONS"]);

/**
 * Except on the server-function surface. SolidStart answers `/_server?id=…&args=…` for ANY method
 * and runs the function for a GET too, so "GET is safe" did not hold there: a link opened by
 * signed-in staff ran any desk action with the attacker's arguments. GET cannot simply be refused —
 * `@solidjs/router`'s `query()` sends every server-function READ as a GET — so a GET runs only when
 * it carries `X-Server-Id`, the header SolidStart's client always sets and no navigation, link,
 * image or form can (a script on another origin could add it only past a CORS preflight this server
 * never answers), and is not marked cross-site. POST keeps the origin checks below (forms posted
 * with JavaScript off are navigations without the header); every other method is refused.
 */
const SERVER_FN_PATH = "/_server";

/** What a request is allowed to prove about itself. */
export const ORIGIN_REFUSAL = "cross-site request refused";

/**
 * Decides whether a request may change state.
 *
 * @param {{ method?: string, headers: Record<string, string | string[] | undefined> }} req
 * @param {string} pathname the request path, used only to separate the proxy from the desk
 * @returns {{ ok: true } | { ok: false, why: string }}
 */
export function allowStateChange(req, pathname) {
  const method = (req.method ?? "GET").toUpperCase();
  // SolidStart's own rule is a bare prefix match (`/_serverx`, `/_server.js` are server-function
  // calls too); never narrower than the framework's.
  const serverFn = pathname.startsWith(SERVER_FN_PATH);
  const header = (name) => {
    const value = req.headers?.[name];
    return Array.isArray(value) ? value[0] : value;
  };
  if (serverFn && (method === "GET" || method === "HEAD")) {
    if (!header("x-server-id")?.trim())
      return { ok: false, why: "a server function opened as a link" };
    const site = header("sec-fetch-site");
    if (site && site !== "same-origin") return { ok: false, why: `sec-fetch-site: ${site}` };
    return { ok: true };
  }
  if (serverFn && method !== "POST") {
    return { ok: false, why: `a server function called with ${method}` };
  }
  if (SAFE.has(method)) return { ok: true };

  const fetchSite = header("sec-fetch-site");
  if (fetchSite) {
    // The browser computed this one. `none` is a user-initiated navigation — a typed URL or a
    // bookmark — which cannot be a POST from another page.
    if (fetchSite === "same-origin" || fetchSite === "none") return { ok: true };
    return { ok: false, why: `sec-fetch-site: ${fetchSite}` };
  }

  const origin = header("origin");
  if (origin && origin !== "null") {
    let originHost;
    try {
      originHost = new URL(origin).host;
    } catch {
      return { ok: false, why: "unparseable origin" };
    }
    if (originHost && originHost === header("host")) return { ok: true };
    return { ok: false, why: "origin does not match host" };
  }

  // Neither header. Not a browser — see the module doc for why that is safe on the proxy and not
  // on the desk.
  if (pathname.startsWith("/v1/")) return { ok: true };
  return { ok: false, why: "no origin and no sec-fetch-site" };
}

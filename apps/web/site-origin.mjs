// SPDX-License-Identifier: Apache-2.0
/**
 * The one public origin this deployment answers on — and the only place a hostname is decided.
 *
 * ## Why this module exists
 *
 * Every absolute URL the site writes out — every `rel=canonical`, JSON-LD `url`, both `og:image`
 * pointers, `sitemap.xml`, `sitemap-static.xml`, `sitemap-tags.xml`, `/llms.txt`, `robots.txt`'s
 * `Sitemap:` line, and `/docs/mcp`'s instruction telling an agent to fetch `{handle}.md` — must
 * name the origin this deployment serves. Written out as a literal, each of them keeps resolving
 * on any other deployment — to somebody else's site: a crawler reading the canonical is told the
 * page it just fetched lives at an address that does not serve it, and an agent following the
 * site's own developer documentation fetches someone else's page. This module is the one place
 * the origin is decided.
 *
 * ## Why it is plain JavaScript rather than TypeScript
 *
 * `serve.mjs` and `profile-markdown.mjs` both need the origin — the first to state the sitemap's
 * absolute URL in `robots.txt`, the second because the markdown twin an agent fetches points at
 * `/docs/api` and `/docs/how-it-works` absolutely. Both are plain Node with no build step and
 * cannot import TypeScript. `profile-markdown.d.mts` already states the rule that follows from
 * that: *"a parity test that checked a second copy … would prove nothing about the bytes an agent
 * fetches"*. So this is ONE implementation, imported by the server at runtime and re-exported to
 * the app through `src/site-origin.ts` — not a transcription with a test holding two copies level.
 *
 * ## The mechanism is the one that already exists — `EVER_NOW_WEB_URL`
 *
 * Nothing is invented here. `EVER_NOW_WEB_URL` is already:
 *
 * - **the ruled sole public-origin input** — spec 016 FR-078: *"The existing `EVER_NOW_WEB_URL`
 *   setting MUST be the sole public-origin input in both Rust and Node: startup accepts only an
 *   absolute HTTP(S) origin with no credentials, non-root path, query, or fragment … Absolute
 *   public URLs MUST be constructed only from that startup-validated origin; foreign/
 *   request-derived origins and open-redirect/SSRF interpretations MUST fail closed."*
 * - **already read by the Rust halves** — `crates/api/src/lib.rs` (magic-link and OAuth return
 *   URLs) and `crates/worker/src/main.rs` (notification deep links), with the same
 *   `http://127.0.0.1:8991` default this file uses so the two languages cannot disagree about an
 *   unconfigured deployment.
 * - **already set per environment** in the configuration the web container reads —
 *   `https://now.ever.co`, `https://now-stage.ever.co`, `https://now-dev.ever.co` for the hosted
 *   service, and the deployment's own origin anywhere else.
 *
 * So there is no second mechanism, no build-time define baked per environment, and no new
 * variable for an operator to learn. One image, three environments, one variable — the same shape
 * `EVER_NOW_API_URL` already has in every `src/server/*.ts`.
 *
 * ## Why the browser half reads `location.origin` instead
 *
 * `process.env` does not exist in a browser, and only one route that carries a canonical hydrates
 * at all (`/login`; every other one is runtime-free — see `src/routes-runtime.ts`). In the browser
 * the origin that served the document IS `location.origin`, by definition — it is the address bar,
 * not a forwarding header, so FR-078's "never trust request-derived origins" is untouched: that
 * rule is about a *server* believing `X-Forwarded-Host`, which nothing here does.
 *
 * The two halves agree on every real deployment, because `EVER_NOW_WEB_URL` is the host the ingress
 * routes. Where they could differ — a misconfigured deployment — the browser is the half that is
 * right, so hydration corrects the served value rather than entrenching it.
 *
 * ## Fail closed on a malformed value
 *
 * A bad `EVER_NOW_WEB_URL` throws, at module load, on the server. `serve.mjs` imports this at boot, so
 * a deployment configured with `now.ever.co` (no scheme), `https://a:b@host` or
 * `https://host/market` refuses to start — the same posture `crates/api/src/main.rs` takes, rather
 * than serving a whole site of quietly wrong URLs. A trailing slash is accepted and normalised
 * away, matching `github_redirect_uri`'s `trim_end_matches('/')` on the Rust side.
 *
 * Held by `src/site-origin.test.ts` (resolution and every refusal, with controls),
 * `tools/check-canonical-origin.mjs` (no literal may come back) and
 * `e2e/canonical-origin.spec.ts` (the served HTML agrees with the host that served it, with a
 * deliberately-wrong-host control).
 */

/**
 * Where an unconfigured deployment says it lives.
 *
 * 🛑 This value is duplicated in `crates/api/src/lib.rs` and `crates/worker/src/main.rs` and the
 * three must move together: a mail link and a canonical that disagree about the same unconfigured
 * stack is exactly the class of bug this module was written to end.
 */
export const DEFAULT_ORIGIN = "http://127.0.0.1:8991";

/** The environment variable that decides it. One input, both languages, all three environments. */
export const ORIGIN_VAR = "EVER_NOW_WEB_URL";

/**
 * The COMPANY home — where the Ever Now wordmark goes, in the bar and in the footer.
 *
 * A click on the logo always goes back to the ever.co home page,
 * while a site's own root is reached by its crumb (" / now"). That destination is a DIFFERENT
 * property from this one, so it cannot come from `EVER_NOW_WEB_URL`, which is this site's own origin
 * and would send the reader straight back to the market.
 *
 * It is a variable rather than a literal for the reason this whole module exists, and the reason
 * `check-canonical-origin.mjs` refuses every exemption: a hard-coded public host keeps resolving
 * after somebody else takes the hostname, so the failure is silent. It is ALSO the three-env rule —
 * a literal would send `now-dev` and `now-stage` to production Ever Now, which is precisely the
 * cross-environment link that rule forbids. One variable, three values, set per environment.
 *
 * Unset resolves to the same local stack as `DEFAULT_ORIGIN`: a developer running one box gets a
 * link that stays on their box, rather than one that silently leaves for production.
 */
export const HOME_VAR = "EVER_NOW_HOME_URL";

/**
 * Resolve the company home. Same normalisation and same failure posture as `resolveOrigin`:
 * an unset or unusable value falls back rather than throwing, because a wordmark that cannot be
 * clicked is a worse outcome than one that points at the local stack.
 */
export function resolveHome(env = process.env) {
  const raw = env[HOME_VAR];
  if (raw === undefined) return DEFAULT_ORIGIN;
  const result = normaliseOrigin(raw);
  // `{ origin }` on success, `{ error }` on failure — the same shape `resolveOrigin` reads a few
  // lines above. An earlier version of this tested `result.ok`, which this module has never
  // returned, so it was always falsy and the configured value was never used: the link silently
  // pointed at the local stack in production while every unit test stayed green.
  if ("error" in result) return DEFAULT_ORIGIN;
  return result.origin;
}

/**
 * Normalises a configured origin, or explains why it cannot be one.
 *
 * The vectors it accepts and refuses are FR-078's list, in order.
 *
 * @param {string} raw
 * @returns {{ origin: string } | { error: string }}
 */
export function normaliseOrigin(raw) {
  const value = raw.trim();
  if (value === "") return { error: `${ORIGIN_VAR} is empty` };
  let url;
  try {
    url = new URL(value);
  } catch {
    return { error: `${ORIGIN_VAR}=${value} is not an absolute URL` };
  }
  if (url.protocol !== "http:" && url.protocol !== "https:") {
    return { error: `${ORIGIN_VAR}=${value} is not http(s)` };
  }
  if (url.username !== "" || url.password !== "") {
    return { error: `${ORIGIN_VAR}=${value} carries credentials` };
  }
  if (url.pathname !== "/") return { error: `${ORIGIN_VAR}=${value} carries a path` };
  if (url.search !== "") return { error: `${ORIGIN_VAR}=${value} carries a query` };
  if (url.hash !== "") return { error: `${ORIGIN_VAR}=${value} carries a fragment` };
  return { origin: url.origin };
}

/**
 * The decision itself, over its two inputs rather than over two globals.
 *
 * It takes them as arguments so the BROWSER half is testable: the branch that matters is "there
 * is no environment", and the only honest way to exercise it under vitest — which runs on Node
 * and needs `process` itself — is to hand this function no environment. Stubbing the global away
 * takes the test runner down with it.
 *
 * @param {Record<string, string | undefined> | undefined} env the environment, or `undefined` in
 *   a browser bundle
 * @param {string | undefined} documentOrigin `location.origin`, or `undefined` with no document
 * @returns {string}
 */
export function resolveOrigin(env, documentOrigin) {
  if (env !== undefined) {
    const raw = env[ORIGIN_VAR];
    if (raw === undefined) return DEFAULT_ORIGIN;
    const result = normaliseOrigin(raw);
    if ("error" in result) throw new Error(`${result.error} — the site cannot say where it lives`);
    return result.origin;
  }
  // Browser. `location.origin` is the document's own origin — what the visitor typed or followed.
  // `"null"` is the string a sandboxed or opaque document reports, and it is not an origin.
  if (documentOrigin !== undefined && documentOrigin !== "" && documentOrigin !== "null") {
    return documentOrigin;
  }
  return DEFAULT_ORIGIN;
}

/**
 * The origin every absolute URL on this site is built from.
 *
 * Server: `EVER_NOW_WEB_URL`. Browser: the origin that actually served the document. Throws on a
 * malformed configured value rather than falling back — a deployment that meant to say where it
 * lives and mistyped it must find out at boot, not through a month of canonicals pointing at a
 * host nobody owns.
 *
 * `typeof` rather than a bare read: `process` is undefined in the client bundle, and a bare
 * reference there is a ReferenceError on the one hydrating page that imports this module.
 *
 * @returns {string}
 */
export function siteOrigin() {
  return resolveOrigin(
    typeof process === "undefined" || typeof process.env === "undefined" ? undefined : process.env,
    typeof location === "undefined" ? undefined : location.origin,
  );
}

// Evaluated at import, so `serve.mjs` (which imports this at boot) refuses to start on a malformed
// value instead of answering 200 with wrong URLs on every page.
siteOrigin();

/**
 * An absolute URL on this site, from a root-relative path.
 *
 * Takes the path already encoded — callers encode their own segments, because only they know
 * which parts are one segment and which are a whole path — and refuses a path that is not
 * root-relative, since `siteUrl("https://elsewhere/x")` would quietly produce a URL on somebody
 * else's host, which is the whole bug this module exists to prevent.
 *
 * @param {string} path
 * @returns {string}
 */
export function siteUrl(path) {
  if (!path.startsWith("/")) throw new Error(`siteUrl: "${path}" is not a root-relative path`);
  return `${siteOrigin()}${path}`;
}

/**
 * The root-relative path of a seller's page: `/@{handle}`.
 *
 * The one place the page address is spelled. Every canonical, link,
 * sitemap entry, JSON-LD `url` and markdown link to a seller's page is built from this — with
 * `siteUrl` around it where the URL must be absolute — so the address cannot drift between
 * surfaces. The `@` is literal (it is valid in a path segment); the handle is encoded as one
 * segment. `${profilePath(handle)}.md` is the markdown twin. Whether the old bare `/{handle}` still
 * answers is `./handle-pages.mjs`'s switch, and changes nothing here.
 *
 * Paths that are not the page keep their own shape: `/og/{handle}.png`, `/badge/…`, `/poster/…`.
 *
 * @param {string} handle
 * @returns {string}
 */
export function profilePath(handle) {
  return `/@${encodeURIComponent(handle)}`;
}

/**
 * This site's host, for prose — `now.ever.co`, not `https://now.ever.co`.
 *
 * User-facing sentences name the host: the checkout step tells a buyer their handle "becomes yours
 * at <host>/<handle>", the dashboard tells a seller to claim a page there, `/start` promises one.
 * Typed in as a literal, every one of them names a host where nothing of the reader's exists on
 * any other deployment. `check-canonical-origin.mjs` refuses that shape (a bare host followed by a
 * path) in code, and this is the function those sentences use instead.
 *
 * A sentence wants the host and not the origin: "a page at https://now.ever.co/you" is not
 * English. Port and userinfo survive if a deployment has them, because a local run really is on
 * `127.0.0.1:8991` and a sentence that hid the port would send the reader nowhere.
 *
 * @returns {string}
 */
export function siteHost() {
  return new URL(siteOrigin()).host;
}

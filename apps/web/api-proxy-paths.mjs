// SPDX-License-Identifier: Apache-2.0
/**
 * Which paths this web server hands to the API instead of rendering.
 *
 * Its own module, beside `site-origin.mjs` and `profile-markdown.mjs`, for one reason: `serve.mjs`
 * calls `.listen()` at module scope, so nothing can import it to test a decision made inside it.
 * An inline `if` there would be a list nobody can test, and a list nobody can test is a list that
 * acquires a hole and keeps it.
 *
 * # 🔴 The hole that matters most is the surface built for agents
 *
 * Without `/mcp` on the list, `POST /mcp` falls through to SSR and answers **404 with an HTML
 * page** at every public origin, while `crates/api/src/mcp.rs` serves five tools in every
 * environment. With `/mcp` missing from the list, a host answers:
 *
 * | path | answer |
 * |---|---|
 * | `/v1/boards/today` | 200 `application/json` |
 * | `/rt/sse` | 200 `text/event-stream` |
 * | `/mcp` | **404 `text/html`** |
 *
 * That is the silent-wrong-response shape the comment in `serve.mjs` is written about —
 * *"SSR answering it with a 200 page would be a redirect that never redirects"* — landing on the
 * client least able to report it: a JSON-RPC caller gets a content type it cannot parse and no hint
 * that the route exists one hop away.
 *
 * # Why the API's routes must not fall through to SSR
 *
 * The SSR handler answers almost anything with a page, so a missed path does not 404 — it returns
 * **200 and HTML** where a stream, a redirect, an image or a JSON-RPC envelope was expected. Each
 * entry below is one of those, and each is a prefix or an exact path rather than a pattern, because
 * the root namespace is where sellers live and a loose match here takes a page away from one.
 */

/**
 * The API's one-endpoint surfaces, matched EXACTLY.
 *
 * `/mcp` is a single JSON-RPC endpoint, not a tree. An exact match is what keeps it from swallowing
 * a future `/mcp/anything` page, and the root name is reserved (`crates/core/src/handle.rs`) so no
 * seller can hold it either way. The trailing-slash form is the same endpoint asked for by a client
 * that appended one.
 */
const EXACT = new Set(["/mcp", "/mcp/"]);

/**
 * The API's subtrees, matched by prefix — each ending in `/` so `/rt/sse` proxies while a seller
 * called `rtx` does not.
 *
 * - `/rt/` — the live event stream. SSR answering it with a page was the original bug this whole
 *   branch exists for.
 * - `/v1/` — the HTTP API, including the bid POST. Money actions go to the API. The header's
 *   search autocomplete fetches `/v1/search` from the browser through this prefix.
 * - `/out/` — the profile-link click-through: the API counts the click and answers 302. A 200 page
 *   here is a redirect that never redirects and a click that never counts.
 * - `/og/`, `/badge/` — generated images.
 */
const PREFIXES = ["/rt/", "/v1/", "/out/", "/og/", "/badge/"];

/**
 * Whether `pathname` belongs to the API rather than to this app.
 *
 * @param {string} pathname a URL pathname, already decoded by `new URL()`.
 * @returns {boolean} true when the request must be proxied rather than rendered.
 */
export function proxiesToApi(pathname) {
  return EXACT.has(pathname) || PREFIXES.some((prefix) => pathname.startsWith(prefix));
}

/** The exact paths, for a test that wants to assert the list rather than restate it. */
export const API_EXACT_PATHS = Object.freeze([...EXACT]);

/** The proxied prefixes, same reason. */
export const API_PATH_PREFIXES = Object.freeze([...PREFIXES]);

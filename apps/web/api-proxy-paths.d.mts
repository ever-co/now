// SPDX-License-Identifier: Apache-2.0
/**
 * Types for `./api-proxy-paths.mjs`.
 *
 * Plain JavaScript for the same reason `head-rules.mjs` and `site-origin.mjs` are: `serve.mjs` runs
 * under plain Node with no build step, and the decision has to be made by the very process holding
 * the request.
 */

/**
 * Whether `pathname` belongs to the API rather than to the web app, and must therefore be proxied
 * rather than rendered.
 *
 * The SSR handler answers almost anything with a page, so a path missing from this decision does
 * not 404 — it returns 200 and HTML where a stream, a redirect, an image or a JSON-RPC envelope was
 * expected. A missing `/mcp` would answer 404 `text/html` at every public origin while the
 * server behind it serves its tools.
 */
export function proxiesToApi(pathname: string): boolean;

/** The API's one-endpoint surfaces, matched exactly (`/mcp`, and the trailing-slash spelling). */
export const API_EXACT_PATHS: readonly string[];

/** The API's subtrees, matched by prefix — each ending in `/` so a lookalike handle is untouched. */
export const API_PATH_PREFIXES: readonly string[];

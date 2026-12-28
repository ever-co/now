// SPDX-License-Identifier: Apache-2.0
/**
 * Where a seller's page lives, and whether the old bare address still answers.
 *
 * A seller's page is `/@{handle}`. It used to be `/{handle}`, and
 * pages elsewhere still link there, so for now BOTH addresses answer 200 with the same page, and
 * `EVER_NOW_BARE_HANDLE_PAGES` is the one switch that later retires the bare one:
 *
 * - unset or `on`: `/{handle}`, `/{handle}.md` and `Accept: text/markdown` on `/{handle}` answer
 *   exactly as `/@{handle}` does;
 * - `off`: they answer the site's normal 404 — **never a redirect**, which is part of the same
 *   decision: the bare form stops being an address rather than becoming a second door to one.
 *
 * Whichever way it is set, every link, canonical, sitemap entry and machine-readable URL the site
 * writes names the `@` form (`profilePath` in `./site-origin.mjs`), so turning the switch off
 * removes nothing the site itself points at.
 *
 * Plain JavaScript for the reason `./site-origin.mjs` gives: `serve.mjs` reads the switch and the
 * address shape at runtime and cannot import TypeScript, and the SSR route must read the very same
 * function rather than a transcription of it. The routing decisions `serve.mjs` makes on these
 * addresses (`markdownHandle`, `caseFold`) live here too, because that file calls `.listen()` at
 * import and nothing could test them where they ran.
 */

import { profilePath } from "./site-origin.mjs";

/** The environment variable that decides whether the bare `/{handle}` still answers. */
export const BARE_PAGES_VAR = "EVER_NOW_BARE_HANDLE_PAGES";

/**
 * The switch's value, or why it cannot be read.
 *
 * Only `on` and `off` are accepted (case and surrounding space ignored); unset or empty is `on`.
 * Anything else is refused rather than guessed at: a deployment that wrote `false` or `0` meaning
 * "off" must find out at boot, not by noticing months later that the old address still answers.
 *
 * @param {string | undefined} raw
 * @returns {{ readonly on: boolean } | { readonly error: string }}
 */
export function parseBarePages(raw) {
  const value = (raw ?? "").trim().toLowerCase();
  if (value === "" || value === "on") return { on: true };
  if (value === "off") return { on: false };
  return { error: `${BARE_PAGES_VAR} must be "on" or "off", got "${raw}"` };
}

/**
 * Whether the bare `/{handle}` answers on this deployment.
 *
 * Throws on a value `parseBarePages` refuses, so `serve.mjs` (which calls this at import) refuses to
 * boot on it. In a browser there is no environment: the answer there is the default, and it can
 * only matter for a client-side navigation to a bare address — which no link this site writes
 * produces, and which a full page load decides on the server anyway.
 *
 * @param {Readonly<Record<string, string | undefined>> | undefined} [env]
 * @returns {boolean}
 */
export function barePagesOn(
  env = typeof process === "undefined" || typeof process.env === "undefined"
    ? undefined
    : process.env,
) {
  const parsed = parseBarePages(env?.[BARE_PAGES_VAR]);
  if ("error" in parsed) throw new Error(parsed.error);
  return parsed.on;
}

/**
 * The handle a root path segment addresses as a seller's page, or `null` when it addresses none.
 *
 * `segment` is the first path segment, already percent-decoded. `@wren` is `wren` always; `wren`
 * is `wren` only while the bare pages answer. Whether the result is a handle at all (shape and
 * reserved names) is the caller's question, asked with its own copy of the regime — this function
 * only strips the address form.
 *
 * @param {string} segment
 * @param {boolean} bareOn
 * @returns {{ readonly handle: string, readonly prefix: "@" | "" } | null}
 */
export function pageAddress(segment, bareOn) {
  if (segment.startsWith("@")) return { handle: segment.slice(1), prefix: "@" };
  return bareOn ? { handle: segment, prefix: "" } : null;
}

/** Percent-decoding that cannot throw: a malformed escape is "not a handle", never a 500. */
const decoded = (raw) => {
  try {
    return decodeURIComponent(raw);
  } catch {
    return null;
  }
};

/**
 * The seller a raw root segment names as a page, or `null` — the one reading of the address that
 * `serve.mjs` and the `[handle]` route share.
 *
 * `raw` is the segment as the URL carries it, still percent-encoded: it is decoded exactly once
 * here, so `/%40wren` is `/@wren` on every surface (the page, its `.md` twin, the case fold and the
 * payment-page headers) rather than a page in one place and a 404 in another. A malformed escape
 * is "not a seller", never a 500. `isHandle` is the caller's copy of the root regime (shape and
 * reserved names).
 *
 * @param {string} raw
 * @param {boolean} bareOn
 * @param {(name: string) => boolean} isHandle
 * @returns {string | null}
 */
export function pageHandleIn(raw, bareOn, isHandle) {
  const segment = decoded(raw);
  if (segment === null) return null;
  const address = pageAddress(segment, bareOn);
  return address && isHandle(address.handle) ? address.handle : null;
}

/**
 * The seller whose markdown twin this request asks for, or `null`.
 *
 * Two triggers, as before the move: the `.md` alias (`/@wren.md`) and `Accept: text/markdown` on
 * the page URL itself (`/@wren`). The bare spellings (`/wren.md`, and `/wren` negotiated) are
 * included only while `bareOn` — with the switch off they fall through to the app's normal 404.
 * A path that matches the alias shape is decided by the alias alone, exactly as `serve.mjs`
 * always decided it: `/docs.md` asked for as markdown is still not a seller.
 *
 * `isHandle` is the caller's copy of the root regime (shape and reserved names).
 *
 * @param {string} pathname
 * @param {string | undefined} accept
 * @param {boolean} bareOn
 * @param {(name: string) => boolean} isHandle
 * @returns {string | null}
 */
export function markdownHandle(pathname, accept, bareOn, isHandle) {
  const alias = /^\/([^/]+)\.md$/.exec(pathname);
  if (alias) return pageHandleIn(alias[1] ?? "", bareOn, isHandle);
  if (/^\/[^/]+$/.test(pathname) && /\btext\/markdown\b/.test(accept ?? "")) {
    return pageHandleIn(pathname.slice(1), bareOn, isHandle);
  }
  return null;
}

/**
 * Where a mixed-case spelling of a seller's page belongs, or `null` when it is not one.
 *
 * `/@Wren` → `/@wren`, `/@Wren.md` → `/@wren.md`; the bare `/Wren` → `/wren` only while `bareOn`
 * (with the switch off there is no redirect of any kind from a bare address). The form asked for
 * is the form answered: this normalises case, never the address form. The caller still has to
 * confirm somebody HOLDS `handle` before redirecting (spec 018 FR-017), and appends the query.
 *
 * @param {string} pathname
 * @param {boolean} bareOn
 * @param {(name: string) => boolean} isHandle
 * @returns {{ readonly handle: string, readonly location: string } | null}
 */
export function caseFold(pathname, bareOn, isHandle) {
  const root = /^\/([^/]+?)(\.md)?$/.exec(pathname);
  if (!root) return null;
  const address = pageAddress(decoded(root[1] ?? "") ?? "", bareOn);
  if (!address) return null;
  const lower = address.handle.toLowerCase();
  if (lower === address.handle || !isHandle(lower)) return null;
  const path = address.prefix === "@" ? profilePath(lower) : `/${encodeURIComponent(lower)}`;
  return { handle: lower, location: `${path}${root[2] ?? ""}` };
}

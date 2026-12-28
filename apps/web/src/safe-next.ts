// SPDX-License-Identifier: Apache-2.0
/**
 * The `?next=` allowlist: the one place a visitor-supplied destination becomes a path this site
 * will actually send a browser to.
 *
 * The sign-in door returns people where they were headed, and "where they were headed" arrives as
 * a query parameter — which is to say, from an attacker exactly as readily as from a visitor. An
 * open redirect on `/login` is a phishing primitive rather than a cosmetic bug: the victim reads a
 * genuine `now.ever.co` link, follows it, and lands on a sign-in form that is not ours. So the
 * parameter is not sanitised here, it is ALLOWLISTED — a candidate must prove it is a same-origin
 * app path, and anything that cannot returns `/dashboard`.
 *
 * # Every rule below closes a real bypass
 *
 * None of them are hypothetical, which is why each carries its own note. The order is cheapest
 * first, but the checks are independent: no rule relies on an earlier one having run.
 *
 * # Refusals are silent, deliberately
 *
 * A refusal returns the default with no error, no flag and no log line. Telling a probe which of
 * its tricks was caught is tuning the next probe for free, and the visitor — who is almost never
 * the attacker — only cares that they landed somewhere sensible.
 *
 * # Purity is deliberate
 *
 * No cookie, no request, no framework. The login page evaluates this while rendering (so the form
 * never echoes an attacker's string back into the HTML) and `~/server/session` evaluates it again
 * on both sides of the round trip. A rule enforced in three places has to be a function.
 */

/** Where a visitor lands when they asked for nowhere in particular — or for somewhere refused. */
export const DEFAULT_NEXT = "/dashboard";

/**
 * The longest `next` this site will carry.
 *
 * Nothing legitimate comes close: the deepest real destination here is a handful of short
 * segments. The cap exists because an absurd value is never a visitor — it is either hunting for
 * a truncation somewhere downstream (a header buffer, a log line, a database column) or making
 * these string scans the expensive part of a request. 512 sits far above every real path and far
 * below either.
 */
const MAX_LENGTH = 512;

/**
 * The allowlisted destination for `raw`: `raw` itself when it is a same-origin app path,
 * [`DEFAULT_NEXT`] otherwise.
 *
 * Total by construction — a malformed, hostile, absent or nonsensical value is a default, never a
 * throw. Callers redirect to the result without further checking; that is the entire contract.
 */
export function safeNext(raw: string | null | undefined): string {
  if (typeof raw !== "string" || raw.length === 0 || raw.length > MAX_LENGTH) return DEFAULT_NEXT;
  if (!isAppPath(raw)) return DEFAULT_NEXT;
  // Percent-decode ONCE and demand the same proof again: `/%2f%2fevil.com` satisfies every
  // literal check above and is `//evil.com` to anything that decodes before redirecting. Once is
  // the right depth — a browser decodes a Location header exactly once, so a doubly-encoded value
  // can only ever resurface as an ordinary same-origin path, never as an authority.
  const decoded = decodeOnce(raw);
  if (decoded === null || !isAppPath(decoded)) return DEFAULT_NEXT;
  // The RAW value is what gets redirected to. It is already a valid path, and re-emitting the
  // decoded form would change the URL the visitor asked for: `%23` is a path character, `#` opens
  // a fragment.
  return raw;
}

/**
 * Whether `candidate` is a path on this origin — the whole allowlist, applied to a value and then
 * again to its percent-decoding.
 */
function isAppPath(candidate: string): boolean {
  // One leading slash, never two. `//evil.com` is protocol-relative: a browser reads it as
  // `https://evil.com`, and it is the single most common way this bug ships.
  if (!candidate.startsWith("/")) return false;
  if (candidate.startsWith("//")) return false;
  // No backslash anywhere. URL parsers normalise `\` to `/` in and around the authority, so
  // `/\evil.com` reaches the network stack as the protocol-relative URL above — with a spelling
  // that walks straight past a check written only against `//`.
  if (candidate.includes("\\")) return false;
  // No control characters, the oldest bypass in this family: browsers strip tab, CR and LF while
  // parsing a URL, so `/java\nscript:x` reaches the parser as something else entirely, a bare CR
  // or LF is what a header injection needs, and NUL truncates the string for anything downstream
  // that is written in C.
  if (hasControlCharacter(candidate)) return false;
  // `:` and `@` are the authority component's punctuation — a scheme's separator and userinfo's.
  // Both are refused in the PATH part, where they are what makes a parser see an authority
  // (`javascript:`, `data:`, `//user@evil.com`). After a `?` or `#` neither can be: the browser
  // has already committed to this origin, so a query or fragment keeps them and `/t?sort=a:b`
  // stays a destination this site can serve.
  //
  // One `@` is allowed, in one place: a seller's page, `/@{handle}`, which is a
  // single segment of the handle shape and nothing else — no dot, no second `@`, no `/` after it —
  // so `/@evil.com` and `/@user@evil` are still refused here.
  const path = candidate.slice(0, pathEnd(candidate));
  if (path.includes(":")) return false;
  if (path.includes("@") && !isSellerPage(path)) return false;
  // Same-origin is NOT the same as safe. This origin deliberately carries a redirector — `/out/{id}`
  // sends a browser to a seller-supplied URL (profiles plugin, documented on /docs/api) — and the
  // link ids are self-service: sign up, claim a handle, PUT a profile link at any destination, read
  // the id back off the saved card. `?next=/out/<id>` would therefore satisfy every shape rule
  // above and still land the visitor on an attacker's sign-in form, which is the precise attack
  // this file exists to stop. The lanes below never RENDER anything a visitor was on their way to;
  // they redirect, proxy or return an image, so none of them can be a legitimate destination.
  return !NEVER_A_DESTINATION.some(
    (prefix) => path === prefix.slice(0, -1) || path.startsWith(prefix),
  );
}

/**
 * Whether a path is exactly a seller's page, `/@{handle}`, with the handle in its ruled shape.
 *
 * The shape is `HANDLE` from `./reserved`, restated rather than imported: this file is evaluated in
 * the sign-in page's client bundle, and the reserved module would bring its whole name list along.
 * `safe-next.test.ts` holds the two level.
 */
const SELLER_PAGE = /^\/@[a-z][a-z0-9-]{2,29}$/;

function isSellerPage(path: string): boolean {
  return SELLER_PAGE.test(path);
}

/**
 * Path prefixes that are never somewhere a visitor "was headed", and so are never a `next`.
 *
 * `/out/` is the dangerous one (an open redirect by design — see `isAppPath`). The rest are the
 * server's own lanes rather than pages: `/v1/` and `/rt/` are proxied to the API, `/og/` renders a
 * share image. Redirecting a freshly signed-in person into any of them is at best a dead end, and
 * in `/out/`'s case a phishing primitive.
 */
const NEVER_A_DESTINATION = ["/out/", "/v1/", "/rt/", "/og/"];

/** Where the path part ends: the first `?` or `#`, or the end of the string. */
function pathEnd(value: string): number {
  const query = value.indexOf("?");
  const fragment = value.indexOf("#");
  if (query === -1) return fragment === -1 ? value.length : fragment;
  if (fragment === -1) return query;
  return Math.min(query, fragment);
}

/** True when `value` carries a C0 control character or DEL — see the call site for why. */
function hasControlCharacter(value: string): boolean {
  for (const character of value) {
    const code = character.charCodeAt(0);
    if (code <= 0x1f || code === 0x7f) return true;
  }
  return false;
}

/** One percent-decode, or `null` when the escapes are malformed. */
function decodeOnce(value: string): string | null {
  try {
    return decodeURIComponent(value);
  } catch {
    // `decodeURIComponent` throws `URIError` on a truncated or invalid escape (`/%`, `/%zz`).
    // Unsafe, not fatal: the caller asked for a destination, not an exception, and a value we
    // cannot read is precisely the kind we must not follow.
    return null;
  }
}

// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only session helpers — the web half of the magic-link contract (`crates/api/src/auth.rs`).
 *
 * # The cookie is the web's business, not the API's
 *
 * The API mints and recognises bearer tokens; it never speaks Set-Cookie (its module doc says
 * why: agents present the same token as `Authorization: Bearer`, and one credential shape serves
 * both callers). So this module is the single home of the browser credential: the `ever_now_session`
 * cookie holds the raw session token exactly as `/v1/auth/verify` returned it, and every
 * server-side call to the API forwards that value as the `x-ever-now-session` header. A token moves
 * between exactly two places — the cookie and that header — and is never logged, rendered, or
 * serialized to a page.
 *
 * # The cookie idiom, verified against the installed packages
 *
 * `getCookie`/`setCookie`/`deleteCookie` come from `@solidjs/start/http` (SolidStart 2.0.4),
 * which wraps h3 v2's helpers and defaults the event argument to the current request
 * (`getRequestEvent().nativeEvent` — see `@solidjs/start/dist/http/http.js`). h3's `setCookie`
 * writes `Set-Cookie` onto `event.res.headers`, and h3's `toResponse` merges those prepared
 * headers into whatever the handler returns (`h3/dist/response.mjs`, `prepareResponse`) — so the
 * same call works in all three response shapes this flow uses: an SSR page render, a hydrated
 * action's RPC response, and the no-JS form-post redirect.
 *
 * # The second cookie: where they were going
 *
 * `ever_now_next` is the only other cookie this site sets, and it is not a credential — it holds the
 * path a visitor was headed for when they hit the sign-in door. It exists because the magic link
 * cannot carry that: the API mints the link's URL (`crates/api/src/auth.rs` builds it from
 * `{web_url}/login/verify`), so the web half has nowhere to write a destination into it. A cookie
 * is the same-device channel this flow already assumes — `/login/check` tells the visitor in so
 * many words to follow the link on the device they want to be signed in on — and it costs
 * nothing when they do not: a link opened on another device simply lands on `/dashboard`.
 *
 * Its value is allowlisted by `safeNext` on the way IN and again on the way OUT. Both, because
 * the two protect different things: writing only allowlisted values keeps hostile text off the
 * visitor's machine under our name, and re-checking on read is what actually holds the redirect,
 * since a cookie jar belongs to the client and can hold anything by the time we read it.
 */

import { deleteCookie, getCookie, setCookie } from "@solidjs/start/http";
import { getRequestEvent } from "solid-js/web";

import { DEFAULT_NEXT, safeNext } from "~/safe-next";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** The one browser credential (pinned contract): value is the raw session token, verbatim. */
const COOKIE = "ever_now_session";

/**
 * 30 days in seconds — the exact `Max-Age` the contract pins, and the same figure as the API's
 * `SESSION_TTL` (`crates/auth`): the cookie and the session it carries expire together, so a
 * browser never holds a cookie for a session the API already refuses.
 */
const SESSION_COOKIE_MAX_AGE = 2_592_000;

/** Where a visitor was headed when they hit the sign-in door. Not a credential — see the module doc. */
const NEXT_COOKIE = "ever_now_next";

/**
 * 15 minutes in seconds — `LOGIN_TOKEN_TTL` (`crates/auth`) to the second: the intent dies with
 * the link that would have served it, so an abandoned sign-in cannot steer next week's.
 */
const NEXT_COOKIE_MAX_AGE = 900;

/** An account as `/v1/me` and `/v1/auth/verify` return it — wire shape verbatim. */
export type Account = {
  /** ULID — the stable identity money and sessions key on. */
  id: string;
  email: string;
  /** The root-namespace handle once claimed (selling needs one; buying does not), else null. */
  handle: string | null;
};

/**
 * The forwarding header for server-side API calls: `{"x-ever-now-session": token}` when the request
 * carries the cookie, `{}` when it does not. Spread it into fetch headers — the empty object
 * keeps call sites unconditional.
 */
export function sessionHeader(): Record<string, string> {
  const token = getCookie(COOKIE);
  return token ? { "x-ever-now-session": token } : {};
}

/**
 * The account behind the current request, or null.
 *
 * Null on ANY failure — missing cookie, dead session, API down, malformed body — because every
 * caller of this function is rendering furniture (the shell) or gating a page, and both degrade
 * to "signed out" honestly. Pages that REQUIRE a session make their own call and fail loudly on
 * their own terms.
 */
export async function currentAccount(): Promise<Account | null> {
  const token = getCookie(COOKIE);
  // No cookie, no upstream call: the shell asks this on EVERY page render, and anonymous
  // traffic — crawlers, agents, most humans — must not generate an API round-trip per view.
  if (!token) return null;
  try {
    const response = await fetch(`${API}/v1/me`, {
      headers: { accept: "application/json", "x-ever-now-session": token },
    });
    if (!response.ok) return null;
    return (await response.json()) as Account;
  } catch {
    return null;
  }
}

/**
 * Requests a magic link for `email`.
 *
 * Returns whether the request was accepted, and whether the API handed back a dev token — the
 * token itself is deliberately DROPPED here: it is a credential, and the dev flow that needs it
 * (the e2e suite, a local developer) reads it from the dev mailbox (`GET /v1/dev/mail?to=`),
 * never from this function. Only the boolean crosses, so the check page can say honestly that
 * no real mail went out.
 *
 * `sent: false` is the API's 422 shape veto and nothing else — a plausible UNKNOWN address
 * still answers ok (no user enumeration, by API design). Any other upstream failure throws:
 * an API outage must surface as an error, not masquerade as a typo in the address.
 */
export async function login(email: string): Promise<{ sent: boolean; dev: boolean }> {
  const response = await fetch(`${API}/v1/auth/login`, {
    method: "POST",
    headers: { accept: "application/json", "content-type": "application/json" },
    body: JSON.stringify({ email }),
  });
  if (response.status === 422) return { sent: false, dev: false };
  if (!response.ok) throw new Error(`login: upstream returned ${response.status}`);
  const body = (await response.json()) as { ok: boolean; dev_token?: string };
  return { sent: true, dev: typeof body.dev_token === "string" };
}

/**
 * Consumes a magic-link token: on success, sets the session cookie on THIS response and returns
 * the account; on the API's 401 (expired, already used, or unknown — one verdict for all three,
 * deliberately) returns null. Any other upstream failure throws, for the same reason as
 * `login`: "the API is down" must never render as "your link is dead".
 */
export async function verify(token: string): Promise<Account | null> {
  const response = await fetch(`${API}/v1/auth/verify`, {
    method: "POST",
    headers: { accept: "application/json", "content-type": "application/json" },
    body: JSON.stringify({ token }),
  });
  if (response.status === 401) return null;
  if (!response.ok) throw new Error(`verify: upstream returned ${response.status}`);
  const body = (await response.json()) as { session_token: string; account: Account };
  setSessionCookie(body.session_token);
  return body.account;
}

/**
 * Sets the session cookie on THIS response. The one writer of `ever_now_session`: the magic link
 * (`verify` above) and the Ever ID callback (`~/server/sign-in`) both end here, so the two doors
 * cannot drift into two cookie shapes.
 */
export function setSessionCookie(sessionToken: string): void {
  setCookie(COOKIE, sessionToken, {
    // The pinned contract, attribute for attribute: Path=/; HttpOnly; SameSite=Lax;
    // Max-Age=2592000 (cookie-es serializes exactly those spellings). HttpOnly because no
    // script has any business reading the token; Lax so the magic link itself — a top-level
    // cross-site navigation from a mail client — still carries the cookie on the hop after.
    path: "/",
    httpOnly: true,
    sameSite: "lax",
    maxAge: SESSION_COOKIE_MAX_AGE,
    // Secure exactly when the request actually travelled over TLS (directly, or attested by a
    // fronting proxy) — so dev and the e2e stack (plain http, per the contract) stay
    // functional while a deployed https origin never sets a session cookie a downgrade could
    // replay. The check can only ADD Secure, never strip it: a spoofed forwarded header on an
    // https request changes nothing.
    ...(requestIsHttps() ? { secure: true } : {}),
  });
}

/**
 * Revokes the presented session at the API (best effort — the endpoint is idempotent) and
 * clears the cookie regardless: the browser credential must die even when the API is
 * unreachable, because the cookie was the only copy of the token and a cleared cookie is a
 * session nobody can present again. The server row then just ages out on its own TTL.
 */
export async function logout(): Promise<void> {
  const token = getCookie(COOKIE);
  if (token) {
    try {
      await fetch(`${API}/v1/auth/logout`, {
        method: "POST",
        headers: { accept: "application/json", "x-ever-now-session": token },
      });
    } catch {
      // Swallowed on purpose — see the doc comment: clearing the cookie is the part that
      // must not fail, and it cannot.
    }
  }
  // h3's deleteCookie is setCookie with Max-Age=0; path must match the set above.
  deleteCookie(COOKIE, { path: "/" });
}

/**
 * Records where this visitor should land once they follow their sign-in link.
 *
 * Allowlisted before it is written, so nothing hostile is ever stored on the visitor's machine
 * under our name. A request naming no destination — or naming one the allowlist refuses — CLEARS
 * the cookie instead of leaving it: a plain `/login` must not inherit an abandoned attempt's
 * destination, and "refused" has to be indistinguishable from "absent" everywhere downstream.
 */
export function rememberNext(requested: string | null | undefined): void {
  const next = safeNext(requested);
  if (next === DEFAULT_NEXT) {
    deleteCookie(NEXT_COOKIE, { path: "/" });
    return;
  }
  setCookie(NEXT_COOKIE, next, {
    path: "/",
    // No script has any business reading it, and nothing on the client needs to.
    httpOnly: true,
    // Lax for the same reason the session cookie is: the magic link arrives as a top-level
    // cross-site navigation out of a mail client, and this cookie has to survive that hop to
    // still be there when `/login/verify` asks.
    sameSite: "lax",
    maxAge: NEXT_COOKIE_MAX_AGE,
    // Same rule, same reasoning as the session cookie above — the check can only ADD Secure.
    ...(requestIsHttps() ? { secure: true } : {}),
  });
}

/**
 * Where the redirect that ends a successful sign-in should point, clearing the cookie that held
 * it: one intent, one use.
 *
 * Allowlisted AGAIN on the way out — see the module doc. The value was allowlisted when written,
 * but the invariant that has to hold is that the FINAL redirect is allowlisted, not that some
 * earlier write was.
 */
export function consumeNext(): string {
  const stored = getCookie(NEXT_COOKIE);
  deleteCookie(NEXT_COOKIE, { path: "/" });
  return safeNext(stored);
}

/**
 * Whether this request arrived over TLS: the request URL's own scheme, or a fronting proxy's
 * `x-forwarded-proto` attestation. Used only to decide the cookie's Secure attribute.
 *
 * Exported so `~/server/consent` can set its cookie under the SAME rule. A
 * second copy of this predicate is how one cookie ends up Secure on a deployed origin and the
 * next one does not — the interesting half is the proxy attestation, and it is exactly the half
 * a re-implementation gets wrong.
 */
export function requestIsHttps(): boolean {
  const event = getRequestEvent();
  if (!event) return false;
  if (new URL(event.request.url).protocol === "https:") return true;
  const forwarded = event.request.headers.get("x-forwarded-proto");
  return forwarded?.split(",")[0]?.trim() === "https";
}

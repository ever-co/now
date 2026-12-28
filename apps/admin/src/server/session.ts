// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only session helpers for the staff origin — the admin half of the magic-link + TOTP
 * contract (`crates/api/src/staff.rs`).
 *
 * # The cookie is this origin's business
 *
 * The API mints and recognises bearer tokens; it never speaks `Set-Cookie`. So this module is the
 * single home of the browser credential: `ever_now_admin_session` holds the raw session token exactly
 * as `POST /v1/staff/auth/verify` returned it, and every server-side call forwards that value as
 * `x-ever-now-session`. A token moves between exactly two places — the cookie and that header — and is
 * never logged, rendered, or serialised into a page.
 *
 * # Why a different cookie name from `apps/web`
 *
 * The origins are already separate, and the API refuses a public-origin session on every staff
 * route (`session.audience`), so this is belt-and-braces. It earns its keep in one real case:
 * during local development both apps run on `127.0.0.1` at different ports, where cookies are
 * shared across ports. One name would mean signing into the admin desk silently replaced the
 * session on `now.ever.co`, and vice versa.
 *
 * # The short life is the point (D97 §1)
 *
 * `STAFF_SESSION_TTL` is twelve hours and ABSOLUTE — no renewal on activity — so the cookie's
 * `Max-Age` is set from the API's own `expires_at` rather than from a constant here. If the API's
 * TTL changes, the cookie follows it in the same deploy, and a browser never holds a cookie for a
 * session the API already refuses.
 */

import { deleteCookie, getCookie, setCookie } from "@solidjs/start/http";
import { getRequestEvent } from "solid-js/web";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** The one browser credential on this origin. */
const COOKIE = "ever_now_admin_session";

/** An account, as the staff routes return it. */
export type StaffAccount = { id: string; email: string };

/** The forwarding header, or `{}` when this request carries no credential. Spread it into fetch. */
export function sessionHeader(): Record<string, string> {
  const token = getCookie(COOKIE);
  return token ? { "x-ever-now-session": token } : {};
}

/** Whether this request presents a credential at all — without asking the API. */
export function hasSession(): boolean {
  return typeof getCookie(COOKIE) === "string";
}

/**
 * Requests a staff magic link.
 *
 * The API answers identically for every plausible address, known or not, and says nothing about
 * whether the address holds a capability — a staff login endpoint that distinguished them would be
 * a "who is staff" oracle for anyone who can reach this origin. This function preserves that: the
 * only thing it reports is whether a link was requested and whether a dev token came back.
 *
 * The dev token itself is deliberately DROPPED. It is a credential; the local flow that needs it
 * reads it from the dev mailbox, never from this function's return value.
 */
export async function requestLink(email: string): Promise<{ sent: boolean; dev: boolean }> {
  const response = await fetch(`${API}/v1/staff/auth/login`, {
    method: "POST",
    headers: { accept: "application/json", "content-type": "application/json" },
    body: JSON.stringify({ email }),
  });
  if (response.status === 422) return { sent: false, dev: false };
  if (response.status === 429) {
    throw new Error("rate-limited: too many sign-in links have been requested for that address");
  }
  if (response.status === 404) {
    // The staff router is not mounted, which means this deployment has no `EVER_NOW_TOTP_KEY`. That is
    // a deliberate closed door (a deployment that cannot verify a second factor must not serve a
    // surface that depends on one), and saying so is far better than "not found".
    throw new Error(
      "this deployment has no second-factor key configured, so the staff surface is closed",
    );
  }
  if (!response.ok) throw new Error(`staff login: upstream returned ${response.status}`);
  const body = (await response.json()) as { ok: boolean; dev_token?: string };
  return { sent: true, dev: typeof body.dev_token === "string" };
}

/**
 * Consumes a magic-link token and sets the session cookie on THIS response.
 *
 * The session that comes back is **not yet staff-grade**: no capability works through it until the
 * second factor has been enrolled and presented. That is the two-step design, not an omission, and
 * `/2fa` is where the second step happens.
 *
 * Returns `null` on the API's 401 — expired, already used, or unknown, one verdict for all three.
 * Any other failure throws, because "the API is down" must never render as "your link is dead".
 */
export async function verifyLink(token: string): Promise<StaffAccount | null> {
  const response = await fetch(`${API}/v1/staff/auth/verify`, {
    method: "POST",
    headers: { accept: "application/json", "content-type": "application/json" },
    body: JSON.stringify({ token }),
  });
  if (response.status === 401) return null;
  if (!response.ok) throw new Error(`staff verify: upstream returned ${response.status}`);
  const body = (await response.json()) as {
    session_token: string;
    expires_at: string;
    account: StaffAccount;
  };
  setCookie(COOKIE, body.session_token, {
    path: "/",
    // No script has any business reading a staff token.
    httpOnly: true,
    // `strict`, not `lax`: unlike the public site, nothing legitimately navigates into this origin
    // from somewhere else — the magic link lands on `/login/verify`, which SETS the cookie rather
    // than needing it. Strict is the tighter option and costs this flow nothing.
    sameSite: "strict",
    // From the API's own expiry, so the cookie and the session it carries die together even if the
    // server's TTL changes. Floored at zero: a clock skew must not mint a session cookie.
    maxAge: Math.max(0, Math.floor((Date.parse(body.expires_at) - Date.now()) / 1000)),
    // Secure exactly when the request really travelled over TLS, so the local http stack stays
    // usable while a deployed https origin never sets a session cookie a downgrade could replay.
    // The check can only ADD Secure, never strip it.
    ...(requestIsHttps() ? { secure: true } : {}),
  });
  return body.account;
}

/**
 * Clears the browser credential.
 *
 * There is no staff logout route on the API: `/v1/auth/logout` revokes a session by token and is
 * the public router's, and a staff session dies on its own twelve-hour ceiling regardless. Clearing
 * the cookie is the part that must not fail, and it cannot — the cookie was the only copy of the
 * token, so a cleared cookie is a session nobody can present again.
 */
export function signOut(): void {
  deleteCookie(COOKIE, { path: "/" });
}

/** Whether this request arrived over TLS — directly, or by a fronting proxy's attestation. */
function requestIsHttps(): boolean {
  const event = getRequestEvent();
  if (!event) return false;
  if (new URL(event.request.url).protocol === "https:") return true;
  const forwarded = event.request.headers.get("x-forwarded-proto");
  return forwarded?.split(",")[0]?.trim() === "https";
}

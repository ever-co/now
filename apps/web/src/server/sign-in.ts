// SPDX-License-Identifier: Apache-2.0
/**
 * Server-only: which sign-in doors this deployment offers, and the browser legs of the Ever ID
 * door (spec 044). The API half is `crates/api/src/sign_in.rs`; its module doc draws the line.
 *
 * # Why the web holds the browser legs
 *
 * The session cookie belongs to this origin (`~/server/session` says why), so the issuer sends
 * the browser back HERE, to `/login/ever-id/callback`, and this module turns the callback into a
 * session the same way `/login/verify` turns a magic link into one: one POST to the API, the raw
 * session token back exactly once, the cookie set on this response.
 *
 * # The binding cookie
 *
 * `ever_now_ever_id` holds the attempt's browser binding — a 256-bit value the API minted with the
 * attempt and stores only as a hash. The API will not spend an attempt without it, so a callback
 * URL that leaks (a log, a screenshot, a synced history) signs nobody in on another device. It is
 * HttpOnly, scoped to `/login/ever-id`, ten minutes long (the attempt's own TTL), SameSite=Lax —
 * the callback is a top-level navigation back from the issuer's site, which Lax admits and Strict
 * would not — and cleared on the callback whatever its outcome: one attempt, one use.
 */

import { deleteCookie, getCookie, setCookie } from "@solidjs/start/http";

import { consumeNext, rememberNext, requestIsHttps, setSessionCookie } from "~/server/session";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/** The browser binding of an Ever ID attempt. Not a session: see the module doc. */
const BINDING_COOKIE = "ever_now_ever_id";

/** The two routes that need the binding, and nothing else on the site. */
const BINDING_PATH = "/login/ever-id";

/** Ten minutes in seconds — the attempt's TTL (`OIDC_LOGIN_TTL`, crates/auth) to the second. */
const BINDING_MAX_AGE = 600;

/** A door the sign-in page can offer, as `GET /v1/auth/providers` lists it. */
export type SignInDoor = {
  id: "ever_id" | "email";
  label: string;
};

/** Today's door — what every deployment offered before spec 044, and the answer when in doubt. */
const EMAIL_ONLY: SignInDoor[] = [{ id: "email", label: "E-mail link" }];

/** How long the sign-in pages wait for the doors before rendering today's door. */
const DOORS_TIMEOUT_MS = 1500;

/** How long an answer is reused. The API settles its doors once, at boot. */
const DOORS_TTL_MS = 60_000;

let remembered: { doors: SignInDoor[]; until: number } | null = null;

/** Forgets the remembered doors. For tests, which stub a different API answer each time. */
export function forgetSignInDoors(): void {
  remembered = null;
}

/**
 * The doors on offer, in the order the API lists them.
 *
 * Falls back to the magic link alone on any failure, including an API that does not answer within
 * 1.5 s: the sign-in page must still render its form when the API is slow or down (the form itself
 * then fails honestly on submit), and a button for a door the API may not be offering would be a
 * dead end. A real answer is reused for a minute, so anonymous views of `/login` and the Get Started
 * page cost at most one API call a minute per process, not one each.
 */
export async function signInDoors(): Promise<SignInDoor[]> {
  if (remembered && remembered.until > Date.now()) return remembered.doors;
  try {
    const response = await fetch(`${API}/v1/auth/providers`, {
      headers: { accept: "application/json" },
      signal: AbortSignal.timeout(DOORS_TIMEOUT_MS),
    });
    if (!response.ok) return EMAIL_ONLY;
    const body = (await response.json()) as { providers?: { id?: unknown; label?: unknown }[] };
    const doors = (body.providers ?? []).flatMap((door): SignInDoor[] =>
      (door.id === "ever_id" || door.id === "email") && typeof door.label === "string"
        ? [{ id: door.id, label: door.label }]
        : [],
    );
    if (doors.length === 0) return EMAIL_ONLY;
    remembered = { doors, until: Date.now() + DOORS_TTL_MS };
    return doors;
  } catch {
    return EMAIL_ONLY;
  }
}

/** A JSON object body, or `null` for anything else (a proxy's HTML page sent with a 2xx). */
async function jsonObject(response: Response): Promise<Record<string, unknown> | null> {
  try {
    const body: unknown = await response.json();
    return typeof body === "object" && body !== null ? (body as Record<string, unknown>) : null;
  } catch {
    return null;
  }
}

/**
 * Starts an Ever ID attempt: remembers where the visitor was going (`~/safe-next`, the same
 * cookie the magic link uses), keeps the attempt's binding in this browser, and returns the
 * issuer's authorization URL to redirect to. `null` when the door is closed or the API or the
 * issuer cannot start one — the page then says so and offers the e-mail link.
 */
export async function startEverId(next: string | null): Promise<string | null> {
  let response: Response;
  try {
    response = await fetch(`${API}/v1/auth/oidc/ever-id/start`, {
      method: "POST",
      headers: { accept: "application/json" },
    });
  } catch {
    return null;
  }
  if (!response.ok) return null;
  const body = await jsonObject(response);
  if (typeof body?.authorize_url !== "string" || typeof body.binding !== "string") return null;
  // Only ever a redirect to an absolute https URL (or loopback http in development): the value
  // comes from our own API, but this is the line that sends a browser off-site.
  if (!/^https:\/\/|^http:\/\/(127\.0\.0\.1|localhost)[:/]/.test(body.authorize_url)) return null;
  rememberNext(next);
  setCookie(BINDING_COOKIE, body.binding, {
    path: BINDING_PATH,
    httpOnly: true,
    sameSite: "lax",
    maxAge: BINDING_MAX_AGE,
    ...(requestIsHttps() ? { secure: true } : {}),
  });
  return body.authorize_url;
}

/** Why a callback did not end in a session — each has its own sentence on the callback page. */
export type EverIdFailure =
  /** The attempt is gone: expired, already used, started in another browser, or no cookie. */
  | "expired"
  /** The visitor cancelled at Ever ID, or Ever ID refused the sign-in. */
  | "denied"
  /** Ever ID has not verified an address for this person, who is new here. */
  | "unverified"
  /**
   * The address already belongs to an Ever Now account this Ever ID is not connected to (it signs
   * in with the e-mail link), or to an account that cannot sign in at all.
   */
  | "in_use"
  /** Ever ID or the API could not be used just now. */
  | "unavailable";

/** The HTTP status the callback page answers with, per failure. */
export const FAILURE_STATUS: Record<EverIdFailure, number> = {
  expired: 401,
  denied: 401,
  unverified: 403,
  in_use: 409,
  unavailable: 502,
};

/**
 * Turns the issuer's callback into a session: on success sets the session cookie on THIS
 * response and returns where to send the visitor (allowlisted again by `consumeNext`); otherwise
 * returns why not, and where the visitor was going, so "start again" can keep it. Called with
 * empty values for a callback too malformed to redeem: it still clears this browser's attempt.
 *
 * ORDER IS LOAD-BEARING, for the reason `/login/verify` gives: the binding and destination cookies
 * are read and cleared BEFORE the session cookie is written, so the session cookie is the last
 * `Set-Cookie` on the response.
 */
export async function finishEverId(query: {
  state: string;
  code: string;
  error: string;
}): Promise<
  { ok: true; destination: string } | { ok: false; failure: EverIdFailure; destination: string }
> {
  const binding = getCookie(BINDING_COOKIE);
  deleteCookie(BINDING_COOKIE, { path: BINDING_PATH });
  const destination = consumeNext();
  const failed = (failure: EverIdFailure) => ({ ok: false as const, failure, destination });
  // The issuer reports a cancel or a refusal as `?error=` (RFC 6749 §4.1.2.1) — nothing to redeem.
  if (query.error !== "") return failed("denied");
  // No binding means this browser did not start the attempt (or took longer than ten minutes):
  // answered locally, without an upstream call for a callback that cannot succeed.
  if (!binding || query.state === "" || query.code === "") return failed("expired");
  let response: Response;
  try {
    response = await fetch(`${API}/v1/auth/oidc/ever-id/finish`, {
      method: "POST",
      headers: { accept: "application/json", "content-type": "application/json" },
      body: JSON.stringify({ state: query.state, code: query.code, binding }),
    });
  } catch {
    return failed("unavailable");
  }
  if (response.ok) {
    const body = await jsonObject(response);
    if (typeof body?.session_token !== "string") return failed("unavailable");
    setSessionCookie(body.session_token);
    return { ok: true, destination };
  }
  switch (response.status) {
    case 401:
    case 404:
      // 404: the door was closed between the start and the callback (a redeploy). From here
      // that is the same dead end as an expired attempt.
      return failed("expired");
    case 403:
      return failed("unverified");
    case 409:
      return failed("in_use");
    default:
      return failed("unavailable");
  }
}

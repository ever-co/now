// SPDX-License-Identifier: Apache-2.0
/**
 * The cookie notice's one piece of state: has this browser been shown it and acknowledged it.
 *
 * # Why this exists, and what it deliberately does NOT do
 *
 * A ruling has all three Ever Now sites carry a cookie notice. That ruling
 * SUPERSEDES the earlier one this site was built to — cookieless analytics, no banner — and the
 * supersession is written down rather than implied: see
 * D74 §2.22, which also records the
 * measurement that shapes everything below.
 *
 * That measurement: **this site gates nothing.** It loads no analytics, sets no advertising or
 * measurement cookie, and makes no third-party request on any page — `e2e/counters.spec.ts`
 * asserts the last one as an EQUALITY against exactly one origin across eight page classes, so it
 * is a checked fact and not a claim. The only cookies are `ever_now_session` and `ever_now_next`, both
 * strictly necessary, plus four `localStorage` preferences that never leave the browser
 * (`/cookies` lists all of them, with this module's own cookie).
 *
 * So there is nothing here to consent TO, and this module holds an ACKNOWLEDGEMENT rather than a
 * consent decision. It has no "granted"/"denied" value and gates no script, because a banner
 * offering to switch off a category that does not exist would be a control whose only behaviour
 * is to look like one — the same dishonesty as a "Reject all" that rejects nothing. The day
 * optional storage is actually adopted, this cookie grows a value and that value must gate the
 * load; the decision record states that as a condition of the adoption, not as a later nicety.
 *
 * # Why a cookie and not `localStorage`
 *
 * The notice must be decided BEFORE the HTML flushes, or it appears after paint and moves the
 * page — this site's layout-shift budget is zero (D64 and the shell's own note in `app.tsx`).
 * Only a cookie is readable on the server. It is `HttpOnly` for the same reason `ever_now_next` is:
 * nothing on the client needs to read it, and the server is the only thing that does.
 */

import { getCookie, setCookie } from "@solidjs/start/http";

import { requestIsHttps } from "./session";

/**
 * The third and last cookie this site sets. Named for what it holds — an acknowledgement — so a
 * reader auditing their cookie jar against `/cookies` finds the same word in both places.
 */
const CONSENT_COOKIE = "ever_now_cookie_notice";

/**
 * The one value it may hold. A single constant rather than a boolean-ish string, so a cookie jar
 * carrying anything else — a truncated value, somebody else's guess — reads as "not acknowledged"
 * and the notice comes back. Failing toward SHOWING the notice is the safe direction.
 */
const ACKNOWLEDGED = "seen";

/**
 * One year in seconds. Long enough that a returning reader is not asked again on every visit,
 * short enough that the notice is re-shown once a year — which is where a policy change would
 * otherwise pass a long-standing visitor silently.
 */
const CONSENT_COOKIE_MAX_AGE = 31_536_000;

/** Whether this browser has already acknowledged the notice. */
export function noticeAcknowledged(): boolean {
  return getCookie(CONSENT_COOKIE) === ACKNOWLEDGED;
}

/**
 * Record the acknowledgement.
 *
 * `SameSite=Lax` and `HttpOnly` like the other two, and `Secure` under the same predicate — the
 * exported one from `./session`, not a second copy of it, because the interesting half is the
 * proxy attestation and that is the half a re-implementation gets wrong.
 */
export function acknowledgeNotice(): void {
  setCookie(CONSENT_COOKIE, ACKNOWLEDGED, {
    path: "/",
    httpOnly: true,
    sameSite: "lax",
    maxAge: CONSENT_COOKIE_MAX_AGE,
    ...(requestIsHttps() ? { secure: true } : {}),
  });
}

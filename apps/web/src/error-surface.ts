// SPDX-License-Identifier: Apache-2.0
/**
 * What the root error boundary does with something thrown past a route.
 *
 * The boundary itself is JSX in `app.tsx`; this is the one decision inside it that can be wrong,
 * pulled out so it can be asserted the way every other rule in this app is — as a pure function
 * with a test, rather than as a line nobody has ever seen execute.
 */

/**
 * Whether a thrown value is a navigation rather than a failure.
 *
 * `redirect()` works by THROWING a `Response`. A boundary that treated one as an error would turn
 * every post-login bounce and every sign-out into a 500 — an error surface manufacturing the
 * errors it exists to display — so the boundary re-throws these untouched and lets the router do
 * its job.
 *
 * # This guard is insurance, and it has never been seen to fire
 *
 * Said plainly because the alternative is a comment that reads as proof. Removing it and running
 * the full suite leaves all 91 tests GREEN, login and sign-out included: in this app, on this
 * version of solid-router, a thrown redirect is handled by the router's own submission and
 * navigation machinery and never reaches the boundary at all.
 *
 * So it is kept for what it costs — nothing — against a framework version where that stops being
 * true, and it is NOT claimed as tested behaviour. What the test beside this asserts is the
 * predicate, not the path: if someone later widens it to `typeof error === "object"`, or narrows
 * it away entirely, that goes red. Whether a redirect ever arrives here is a question only the
 * framework can answer, and today it answers no.
 */
export function thrownIsRedirect(error: unknown): error is Response {
  return error instanceof Response;
}

// SPDX-License-Identifier: Apache-2.0
/**
 * The per-request Content-Security-Policy nonce, for the two inline scripts this site emits.
 *
 * # Why a nonce exists at all on a site with no framework on its payment pages
 *
 * The checkout design (§10.4) reasoned that the payment pages could carry a `script-src` without
 * `'unsafe-inline'` and without a nonce, *because they are runtime-free* — no framework bootstrap,
 * no hydration blob. That reasoning was right about the framework and wrong about the document:
 * two inline scripts survive on those pages regardless of hydration.
 *
 *  1. **The theme script** (`entry-server.tsx`) — it must run before first paint or a dark-themed
 *     page flashes white, so it cannot be an external file: a round trip beats it every time.
 *  2. **The JSON-LD block** on the seller page (`[handle].tsx`, built by `profile/jsonld.ts`) —
 *     `application/ld+json` is data, but a browser still evaluates it against `script-src`, which
 *     is why Google's own structured data guidance tells you to nonce it under a strict policy.
 *     It renders on BOTH of that page's 200 branches — a seller with a listing and a seller with
 *     only a card — so the nonce is read once, at the page level, rather than per branch.
 *
 * So the choice was between `'unsafe-inline'` (which makes `script-src` decorative on exactly the
 * pages where it matters most), a hash (which breaks silently the first time somebody edits the
 * theme script's whitespace), and a nonce. A nonce is the only one of the three that both keeps
 * the policy meaningful and fails loudly rather than quietly.
 *
 * # How the value gets here
 *
 * `serve.mjs` mints one per request for a payment path, puts it in the `script-src` it sets, and
 * forwards it to the SSR handler as a request header — always last, so a client cannot supply its
 * own. Absent that header there is **no CSP on the response either** (`vite dev`, every
 * non-payment page), so returning `""` and stamping no attribute is correct rather than degraded:
 * an unrestricted page needs no permission slip.
 */

import { getRequestEvent } from "solid-js/web";

/** The header `serve.mjs` and this module agree on. Pinned in one place, read in two. */
export const CSP_NONCE_HEADER = "x-ever-now-csp-nonce";

/**
 * The nonce for this request, or `""` when the response carries no policy.
 *
 * Callers pass `cspNonce() || undefined` so that "no policy" renders no attribute at all —
 * `nonce=""` on a page that *does* have a policy would be an attribute that authorises nothing
 * and looks like it does.
 */
export function cspNonce(): string {
  const event = getRequestEvent();
  if (!event) return "";
  try {
    return event.request.headers.get(CSP_NONCE_HEADER) ?? "";
  } catch {
    return "";
  }
}

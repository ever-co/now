// SPDX-License-Identifier: Apache-2.0
/**
 * The seller's receiving position — `GET /v1/my/payouts` and `POST /v1/my/payouts/onboard`.
 *
 * # Why this is its own module and not another pair of functions in `my.ts`
 *
 * `my.ts` is already 1,200 lines and reaches the session, the API base, `~/dashboard/feedback`
 * and half a dozen view types. These two calls need the session and the API base and nothing
 * else — and one of them decides WHERE A SELLER'S MONEY GOES, which is worth being able to read
 * in one screen.
 *
 * # No bank detail passes through here, by design
 *
 * `onboard` does not take an account number, a sort code, an IBAN or a document. It takes a
 * two-letter country and hands back a URL on the rail's own domain; the seller types their
 * details into the rail's hosted form, on the rail's origin, under the rail's TLS. That is
 * FR-032, and it is also why the whole desk is a redirect rather than a form: a field on an Ever Now
 * page is a field Ever Now could log, and the only way to be sure it is not is not to have it.
 */

import { getCookie } from "@solidjs/start/http";

import type { PayoutStanding, PayoutUnread } from "~/dashboard/payouts";
import { refusalText } from "./refusal-text";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

function sessionToken(): string | undefined {
  return getCookie("ever_now_session") || undefined;
}

/**
 * Where the session's payouts stand, or which of three reasons there is nothing to stand:
 *
 * - **`signed-out`** (401, or no session cookie) — the route is behind the dashboard, so this is
 *   a session that expired between render and fetch.
 * - **`no-handle`** (409) — earnings are recorded against `seller:{handle}`, so an account
 *   without one has nothing to be paid. The handle step is the real answer, and the desk says so.
 * - **`no-rail`** (503) — a legitimate self-hosted configuration, which `payoutDesk` renders as a
 *   sentence rather than an error.
 *
 * Anything else throws: a 500 from the API is not "you have no payouts", and rendering it as one
 * would tell a seller their money has nowhere to go when in fact we simply failed to ask.
 */
export async function payoutStanding(): Promise<PayoutStanding | PayoutUnread> {
  const token = sessionToken();
  if (!token) return "signed-out";
  const response = await fetch(`${API}/v1/my/payouts`, {
    headers: { accept: "application/json", "x-ever-now-session": token },
  });
  // Told apart, because each is a different sentence: a seller without a handle told that the
  // deployment "has no payout rail" goes looking for a fault that is not there.
  if (response.status === 401) return "signed-out";
  if (response.status === 409) return "no-handle";
  if (response.status === 503) return "no-rail";
  if (!response.ok) {
    throw new Error(`my/payouts: upstream returned ${response.status}`);
  }
  return (await response.json()) as PayoutStanding;
}

/**
 * What came back from asking the rail to start (or resume) onboarding.
 *
 * `url` is the rail's hosted link. It expires in minutes and is single-use, which is why the desk
 * mints a fresh one on every click rather than caching one — see the module note on
 * `crates/checkout/src/payouts.rs`.
 */
export type OnboardStart =
  | { readonly ok: true; readonly url: string }
  | { readonly ok: false; readonly error: string };

/**
 * POST `/v1/my/payouts/onboard` — create or resume the receiving position.
 *
 * The API's refusal is passed through verbatim, as every other `/v1/my` write's is: it carries
 * the part the seller can act on ("country must be a two-letter ISO-3166 code", or the entity's
 * payout regions refusing theirs), and a paraphrase would lose exactly that. `refusalText`
 * unwraps the RFC 9457 problem document the API now wraps errors in, so what reaches the page is
 * the sentence rather than the envelope.
 */
export async function startPayoutOnboarding(country: string): Promise<OnboardStart> {
  const token = sessionToken();
  if (!token) {
    return { ok: false, error: "your session has ended: sign in again" };
  }
  const response = await fetch(`${API}/v1/my/payouts/onboard`, {
    method: "POST",
    headers: {
      accept: "application/json",
      "content-type": "application/json",
      "x-ever-now-session": token,
    },
    body: JSON.stringify({ country }),
  });
  if (!response.ok) {
    return { ok: false, error: refusalText(await response.text(), response.status) };
  }
  const body = (await response.json()) as { url?: unknown };
  if (typeof body.url !== "string" || !body.url) {
    // The rail answered 200 and gave us nowhere to send them. Saying so beats redirecting to
    // `undefined`, which is what a blind `location = body.url` would do.
    return {
      ok: false,
      error:
        "the payment rail accepted the request but did not return a setup link. Nothing was " +
        "changed, so it is safe to try again",
    };
  }
  return { ok: true, url: body.url };
}

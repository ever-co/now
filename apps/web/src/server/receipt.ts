// SPDX-License-Identifier: Apache-2.0
/**
 * The record of a completed purchase — `GET /v1/checkout/intents/{id}/receipt`.
 *
 * # Why the token is a parameter and not a session
 *
 * A receipt is reached from a link in a confirmation mail, by somebody who may not be signed in on
 * the device they opened it on — and under this product's own rule, paying is how an account is
 * created, so a buyer's first receipt predates their first sign-in. The checkout's `public_token`
 * is the capability, exactly as it is for the payment sheet's own poll.
 *
 * The API answers `404` for an unknown id, a wrong token, and a checkout that never booked — the
 * three are indistinguishable from outside on purpose, so the id space cannot be probed for other
 * people's purchases. This module keeps that property by folding all of them into `null`.
 */

import type { Receipt } from "~/checkout/receipt";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * The receipt, or `null` when there is not one to show.
 *
 * `null` covers every refusal the API makes, deliberately: the page renders one sentence for all
 * of them. Distinguishing "wrong token" from "no such purchase" on the page would hand back
 * exactly the difference the API's single `404` exists to withhold.
 *
 * Anything that is not a 404 throws. A 500 from the API is not "you have no receipt", and
 * rendering it as one would tell somebody their purchase left no record when in fact we failed to
 * ask.
 */
export async function receipt(id: string, token: string): Promise<Receipt | null> {
  if (!id || !token) return null;
  const response = await fetch(
    `${API}/v1/checkout/intents/${encodeURIComponent(id)}/receipt?token=${encodeURIComponent(token)}`,
    { headers: { accept: "application/json" } },
  );
  if (response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`checkout receipt: upstream returned ${response.status}`);
  }
  return (await response.json()) as Receipt;
}

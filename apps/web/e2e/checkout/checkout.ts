// SPDX-License-Identifier: Apache-2.0
/**
 * The product-level moves a checkout spec makes: quote a payment, pay it, tell the API about it,
 * and read back what the API actually recorded.
 *
 * Everything here goes through the real HTTP surface except the reads of `checkout_intent` and
 * `ever_now_rail_call`, which are SQL for the reason `helpers.ts` states: the API deliberately does not
 * expose them. `GET /v1/checkout/intents/{id}` omits `rail_ref` on purpose — the row carries the
 * buyer's address and the rail's payer object, and a poll response ends up in browser history — so
 * a spec that needs to name the PaymentIntent at Stripe reads the row rather than inventing a way
 * for the product to leak it.
 */

import { sql } from "../helpers";
import {
  CHECKOUT_API,
  deliverIntentEvent,
  payIntentServerSide,
  readIntent,
  type StripeIntent,
} from "./stack";

/** The versions a payment page must display, and what this deployment takes payment on. */
export type Terms = {
  readonly tos: string;
  readonly privacy: string;
  readonly disclosures: string;
  readonly checkout: boolean;
  readonly required: boolean;
};

let cachedTerms: Terms | null = null;

/** `GET /v1/checkout/terms` — cached per worker; it is a constant of the deployment. */
export async function terms(): Promise<Terms> {
  if (cachedTerms) return cachedTerms;
  const response = await fetch(`${CHECKOUT_API}/v1/checkout/terms`);
  if (!response.ok) throw new Error(`checkout/terms answered ${response.status}`);
  cachedTerms = (await response.json()) as Terms;
  return cachedTerms;
}

/** What a prepared checkout looks like to the page that asked for it. */
export type Prepared = {
  readonly checkout_id: string;
  readonly public_token: string;
  readonly state: string;
  readonly kind: string;
  readonly surface: string;
  readonly mode: string;
  readonly client_secret: string;
  readonly publishable_key: string;
  readonly amount_minor: number;
  readonly fee_minor: number;
  readonly charged_minor: number;
  readonly currency: string;
  readonly lane: string;
  readonly minimum_next_bid_minor: number | null;
  readonly disclosures: Record<string, unknown>;
  readonly return_url: string;
  readonly replayed: boolean;
};

/** What a checkout looks like to a poll — the narrow, history-safe view. */
export type CheckoutState = {
  readonly checkout_id: string;
  readonly state: string;
  readonly kind: string;
  readonly surface: string;
  readonly mode: string;
  readonly amount_minor: number;
  readonly fee_minor: number;
  readonly charged_minor: number;
  readonly lane: string;
  readonly domain_ref: string | null;
  readonly refusal_reason: string | null;
  readonly last_failure: string | null;
  readonly account_created: boolean;
  readonly signin_link_sent: boolean;
};

/** A checkout as posted. `accept` is filled from the live terms unless a spec is testing staleness. */
export type IntentBody = {
  kind: "bid" | "claim" | "activation";
  seller?: string;
  tag?: string;
  market?: string;
  locale?: string;
  handle?: string;
  amount_minor?: number;
  currency?: string;
  email?: string;
  idempotency_key: string;
  accept?: { tos: string; privacy: string };
};

/** The raw answer, so a spec can assert on a refusal's status and words. */
export type IntentAnswer = {
  readonly status: number;
  readonly body: Prepared | null;
  readonly text: string;
};

/**
 * `POST /v1/checkout/intents`.
 *
 * `session` is the `x-ever-now-session` token when the buyer is signed in. Omitting it is the
 * signed-out lane — the one that mints an account — and is the default because that is the lane
 * the rulings are about.
 */
export async function startCheckout(body: IntentBody, session?: string): Promise<IntentAnswer> {
  const current = await terms();
  const response = await fetch(`${CHECKOUT_API}/v1/checkout/intents`, {
    method: "POST",
    headers: {
      "content-type": "application/json",
      ...(session ? { "x-ever-now-session": session } : {}),
    },
    body: JSON.stringify({
      ...body,
      accept: body.accept ?? { tos: current.tos, privacy: current.privacy },
    }),
  });
  const text = await response.text();
  let parsed: Prepared | null = null;
  try {
    parsed = JSON.parse(text) as Prepared;
  } catch {
    parsed = null;
  }
  return { status: response.status, body: response.ok ? parsed : null, text };
}

/** The same, refusing anything but a prepared checkout — for the many callers that only seed. */
export async function prepareCheckout(body: IntentBody, session?: string): Promise<Prepared> {
  const answer = await startCheckout(body, session);
  if (!answer.body) {
    throw new Error(
      `checkout/intents answered ${answer.status} for a ${body.kind}: ${answer.text}`,
    );
  }
  return answer.body;
}

/** `GET /v1/checkout/intents/{id}?token=` — what the sheet and `/pay/return` read. */
export async function checkoutState(id: string, token: string): Promise<CheckoutState> {
  const response = await fetch(
    `${CHECKOUT_API}/v1/checkout/intents/${encodeURIComponent(id)}?token=${encodeURIComponent(token)}`,
  );
  if (!response.ok) {
    throw new Error(`checkout state ${id} answered ${response.status}: ${await response.text()}`);
  }
  return (await response.json()) as CheckoutState;
}

/** The row as stored — including the rail reference the API deliberately never serves. */
export async function checkoutRow(id: string): Promise<{
  state: string;
  rail_ref: string | null;
  rail_mode: string;
  surface: string;
  lane: string;
  domain_ref: string | null;
  account_id: string | null;
  buyer_email: string;
  account_created: boolean;
  signin_link_sent: boolean;
  refusal_reason: string | null;
  idempotency_key: string;
}> {
  const rows = await sql<{
    state: string;
    rail_ref: string | null;
    rail_mode: string;
    surface: string;
    lane: string;
    domain_ref: string | null;
    account_id: string | null;
    buyer_email: string;
    account_created: boolean;
    signin_link_sent: boolean;
    refusal_reason: string | null;
    idempotency_key: string;
  }>(
    `SELECT state, rail_ref, rail_mode, surface, lane, domain_ref, account_id, buyer_email,
            account_created, signin_link_sent, refusal_reason, idempotency_key
       FROM checkout_intent WHERE id = $1`,
    [id],
  );
  const row = rows[0];
  if (!row) throw new Error(`no checkout_intent row for ${id}`);
  return row;
}

/** The PaymentIntent a prepared checkout is waiting on, as the server recorded it. */
export async function paymentOf(checkoutId: string): Promise<string> {
  const row = await checkoutRow(checkoutId);
  if (!row.rail_ref) throw new Error(`checkout ${checkoutId} has no rail reference`);
  return row.rail_ref;
}

/**
 * Every `ever_now_rail_call` the worker made against one rail object.
 *
 * This is where "the worker adopted the browser's payment" is either true or not: an adopt writes
 * a row whose `rail_ref` is the checkout's OWN PaymentIntent, while a worker that authorised its
 * own would write a different one.
 */
export function railCallsFor(
  railRef: string,
): Promise<{ op: string; state: string; rail_ref: string | null; last_error: string | null }[]> {
  return sql(
    `SELECT op, state, rail_ref, last_error FROM ever_now_rail_call
      WHERE rail_ref = $1 ORDER BY created_at`,
    [railRef],
  );
}

/**
 * The release calls made on one payer's behalf.
 *
 * A release is the one movement that records **no** `rail_ref`: cancelling an authorisation
 * produces no new object at the rail, so `Outcome::RecordOnly(None)` is correct and
 * {@link railCallsFor} cannot find it — which is how a perfectly working release first looked like
 * a missing one here. The command itself is stored verbatim, and it names the payer, so that is
 * what this asks. `MoneyCommand` serialises externally tagged, hence the `ReleaseHold` level.
 */
export function releaseCallsForPayer(
  accountId: string,
): Promise<{ op: string; state: string; last_error: string | null }[]> {
  return sql(
    `SELECT op, state, last_error FROM ever_now_rail_call
      WHERE op = 'release' AND command->'ReleaseHold'->>'payer' = $1
      ORDER BY created_at`,
    [accountId],
  );
}

/** Ledger entries of a given kind whose reference carries this idempotency key. */
export async function ledgerKinds(key: string): Promise<string[]> {
  const rows = await sql<{ kind: string }>(
    "SELECT kind FROM ledger_entry WHERE reference LIKE $1 ORDER BY id",
    [`%${key}%`],
  );
  return rows.map((row) => row.kind);
}

/** Does an account exist for this address? The absence side needs a control, and specs give one. */
export async function accountExists(email: string): Promise<boolean> {
  const rows = await sql<{ n: string }>(
    "SELECT count(*)::text AS n FROM account WHERE email = $1",
    [email.trim().toLowerCase()],
  );
  return Number(rows[0]?.n ?? 0) > 0;
}

/** A unique buyer address. The intents route limits five per address per fifteen minutes. */
export function uniqueEmail(label: string): string {
  return `${label}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}@buyer.test`;
}

/**
 * Buys something end to end WITHOUT a browser: quote, confirm the card at Stripe, tell the API.
 *
 * This is the seeding path — opening a round so the next bid is a hold, or standing up a rival so
 * there is somebody to outbid. The spec that is actually about the card box uses the real iframe;
 * using it everywhere would make every setup step a minute long and would prove the same thing
 * five times.
 *
 * Returns the checkout, the PaymentIntent as Stripe last reported it, and what the delivery said.
 */
export async function buyWithoutABrowser(
  body: IntentBody,
  session?: string,
): Promise<{
  prepared: Prepared;
  payment: string;
  intent: StripeIntent;
  outcome: string;
  replay: boolean;
}> {
  const prepared = await prepareCheckout(body, session);
  const payment = await paymentOf(prepared.checkout_id);
  await payIntentServerSide(payment);
  const answer = await deliverIntentEvent(payment);
  if (answer.status !== 200) {
    throw new Error(
      `the webhook for ${payment} answered ${answer.status}: ${JSON.stringify(answer.body)}`,
    );
  }
  return {
    prepared,
    payment,
    intent: await readIntent(payment),
    outcome: answer.body.outcome ?? "",
    replay: answer.body.replay === true,
  };
}

/**
 * Opens the auction on a listing by selling its current slot.
 *
 * A bid on an IDLE listing is a buy-now, so the FIRST purchase is always a sale and the round it
 * opens is what a second bid can lead. A spec that skipped this and asserted "the bid leads" would
 * be asserting about a sale, and would pass while proving nothing about the auction.
 */
export async function openTheRound(seller: string, amountMinor: number): Promise<string> {
  const bought = await buyWithoutABrowser({
    kind: "bid",
    seller,
    amount_minor: amountMinor,
    currency: "USD",
    email: uniqueEmail("opener"),
    idempotency_key: `open-${seller}-${Date.now().toString(36)}`,
  });
  if (!bought.outcome.startsWith("booked:")) {
    throw new Error(`opening the round on ${seller} did not book: ${bought.outcome}`);
  }
  return bought.payment;
}

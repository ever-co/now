// SPDX-License-Identifier: Apache-2.0
/**
 * The second stack: a real Stripe TEST-mode rail, and the tools a spec needs to drive it.
 *
 * # Why there are two stacks rather than one with a switch
 *
 * The existing suite runs against `EVER_NOW_RAIL=fake EVER_NOW_DEMO_MODE=1`, where the direct money lanes
 * are open and a bid is one POST. Under a real rail neither of those is true: `POST
 * /v1/sellers/{s}/bids` answers `402` (the launch posture — a bid must be paid for), and the
 * worker's `authorize` would have to reach Stripe with a card nobody has put on file. So the two
 * postures are not two settings of one suite; they are two different products' worth of
 * preconditions, and a spec written for one cannot seed itself on the other.
 *
 * They therefore get separate stacks — separate ports (8892/8893), separate database
 * (`ever_now_e2e_checkout`), separate Playwright config — and `bootStack` in `../global-setup` is
 * shared so the parts that were expensive to learn (staleness refusal, port checks, the worker
 * liveness gate) exist once.
 *
 * # How a spec reaches the right one
 *
 * `helpers.ts` addresses the stack through `E2E_API` / `E2E_DB`, which read the environment.
 * {@link pinStack} sets those variables, and `playwright.checkout.config.ts` calls it at module
 * load — the earliest point there is, and before Playwright forks the worker processes that
 * inherit them. That inheritance is an assumption, so {@link test} asserts it rather than trusting
 * it: a checkout spec that seeded a seller on 8890 and then asked 8892 about it would fail as "the
 * product lost my listing", which is a lie about the product.
 *
 * # Never live money
 *
 * The key is read from `STRIPE_SECRET_TEST_KEY` — the same variable and the same refusal as
 * `payments-stripe/tests/stripe_test_mode.rs`. A key that is not `sk_test_`/`rk_test_` is refused
 * by shape, never by value, and no key is ever printed.
 */

import { randomBytes } from "node:crypto";
import { test as base, expect } from "@playwright/test";

/** Where the checkout stack listens. Its own ports, so it can run beside the fake one. */
export const CHECKOUT_API_PORT = "8892";
export const CHECKOUT_WEB_PORT = "8893";
export const CHECKOUT_API = `http://127.0.0.1:${CHECKOUT_API_PORT}`;
export const CHECKOUT_WEB = `http://127.0.0.1:${CHECKOUT_WEB_PORT}`;
/** Its own database: a live worker sharing one with another stack claims the other's jobs. */
/**
 * The database this run uses.
 *
 * The default serves a developer with the dev stack up. **In CI it is a refusal**, and that is
 * the point. The port is assigned at run time and written to `$GITHUB_ENV` by the first step of
 * the job, so an unset variable means that step did not run — and quietly falling back to the
 * old fixed port would connect to whatever happens to be on it, or to nothing, with the same
 * silence either way. On a developer's box that port IS the dev database.
 */
function checkoutDatabaseUrl(): string {
  const configured = process.env.EVER_NOW_E2E_CHECKOUT_DATABASE_URL;
  if (configured) return configured;
  if (process.env.CI) {
    throw new Error(
      "EVER_NOW_E2E_CHECKOUT_DATABASE_URL is not set. In CI the database port is assigned at run time and written " +
        "to $GITHUB_ENV by the job's first step; unset means that step did not run, and a fixed " +
        "fallback would silently target the wrong database.",
    );
  }
  return "postgres://ever_now:ever_now@localhost:55440/ever_now_e2e_checkout";
}

export const CHECKOUT_DB = checkoutDatabaseUrl();

/** The entity every row, every ledger entry and every Stripe call is stamped with (D66). */
export const PLATFORM_ENTITY = "ever-technologies-ltd";

/** The variable the endpoint secret travels on, from the config to the API to the specs. */
const WEBHOOK_SECRET_ENV = "EVER_NOW_E2E_STRIPE_WEBHOOK_SECRET";
const CONNECT_SECRET_ENV = "EVER_NOW_E2E_STRIPE_CONNECT_WEBHOOK_SECRET";

/**
 * Points `helpers.ts` at this stack and mints the run's endpoint secrets.
 *
 * Called from the config's module body so it happens before `global-setup` is imported and before
 * any worker is forked. Idempotent, and every assignment is `??=`, so an outer environment (a CI
 * job that wants a different database) still wins.
 *
 * The endpoint secret is MINTED here rather than taken from the environment: a
 * `STRIPE_WEBHOOK_SECRET` found there belongs to some other endpoint, and signing this run's
 * events with it would prove the verifier accepts a secret nobody configured. One value, minted
 * once, handed to the API at boot and used by the specs to sign — which is exactly the shape of
 * the real arrangement, where Stripe holds one end and the API the other.
 */
export function pinStack(): void {
  process.env.E2E_API_URL ??= CHECKOUT_API;
  process.env.E2E_WEB_URL ??= CHECKOUT_WEB;
  process.env.E2E_DATABASE_URL ??= CHECKOUT_DB;
  process.env[WEBHOOK_SECRET_ENV] ??= `whsec_${randomBytes(24).toString("hex")}`;
  process.env[CONNECT_SECRET_ENV] ??= `whsec_${randomBytes(24).toString("hex")}`;
}

/**
 * The test-mode secret key, or `null` when this machine has none.
 *
 * Refuses a live key outright — by prefix, so the message names the shape and never the value.
 * The refusal is a throw rather than a skip: a live key in this variable is a misconfiguration
 * that would move real money through a suite that cancels payments for a living.
 */
export function stripeTestKey(): string | null {
  const key = process.env.STRIPE_SECRET_TEST_KEY;
  if (!key) return null;
  if (!key.startsWith("sk_test_") && !key.startsWith("rk_test_")) {
    throw new Error(
      "STRIPE_SECRET_TEST_KEY does not look like a TEST-mode key. Refusing to run: this suite " +
        "authorises, captures, refunds and cancels payments, and it must never do that with real " +
        "money.",
    );
  }
  return key;
}

/** The publishable key the API serves to the browser. Absent is a boot refusal at the rail. */
export function stripePublishableTestKey(): string | null {
  return process.env.STRIPE_PUBLISHABLE_TEST_KEY ?? null;
}

/** True when this machine can run the checkout suite at all. */
export function hasStripeCredentials(): boolean {
  return stripeTestKey() !== null && stripePublishableTestKey() !== null;
}

/** The endpoint secret this run's API was booted with. */
export function webhookSecret(): string {
  const secret = process.env[WEBHOOK_SECRET_ENV];
  if (!secret) {
    throw new Error(
      `${WEBHOOK_SECRET_ENV} is not set in this process. It is minted by ` +
        "playwright.checkout.config.ts and inherited by the workers; without it a spec would sign " +
        "events with a secret the API does not hold, and every delivery would 400.",
    );
  }
  return secret;
}

/** The connected-accounts endpoint secret, for the payee stream. */
export function connectWebhookSecret(): string {
  const secret = process.env[CONNECT_SECRET_ENV];
  if (!secret) throw new Error(`${CONNECT_SECRET_ENV} is not set in this process.`);
  return secret;
}

/**
 * One call to Stripe's REST API with the run's test key.
 *
 * `fetch` rather than the Stripe CLI or a client library: the CLI is installed on this machine but
 * not on the ARC runners, and a suite that needs a tool CI does not have is a suite CI cannot run.
 * The form encoding is Stripe's own (`a[b]=c`), so a caller writes the parameters exactly as the
 * API reference does.
 *
 * # Errors
 * Throws with Stripe's own message and the request that produced it. The key never appears.
 */
export async function stripeApi<T = Record<string, unknown>>(
  method: "GET" | "POST",
  path: string,
  form?: Record<string, string>,
): Promise<T> {
  const key = stripeTestKey();
  if (!key) throw new Error("stripeApi called without STRIPE_SECRET_TEST_KEY");
  const body = form ? new URLSearchParams(form).toString() : undefined;
  const response = await fetch(`https://api.stripe.com${path}`, {
    method,
    headers: {
      authorization: `Bearer ${key}`,
      ...(body === undefined ? {} : { "content-type": "application/x-www-form-urlencoded" }),
    },
    ...(body === undefined ? {} : { body }),
  });
  const parsed = (await response.json()) as {
    error?: { message?: string; code?: string; type?: string };
  };
  if (!response.ok) {
    const error = parsed.error ?? {};
    throw new Error(
      `Stripe refused ${method} ${path} with ${response.status}: ` +
        `${error.type ?? "error"}/${error.code ?? "-"} — ${error.message ?? "(no message)"}`,
    );
  }
  return parsed as T;
}

/** The fields of a PaymentIntent this suite reads back. */
export type StripeIntent = {
  readonly id: string;
  readonly status: string;
  readonly amount: number;
  readonly currency: string;
  readonly capture_method: string;
  readonly latest_charge?: string | null;
  readonly metadata?: Record<string, string>;
};

/** Reads a PaymentIntent at Stripe — the fact, not our record of it. */
export function readIntent(id: string): Promise<StripeIntent> {
  return stripeApi<StripeIntent>("GET", `/v1/payment_intents/${id}`);
}

/**
 * A fresh card PaymentMethod from Stripe's shared `tok_visa` test token.
 *
 * Not `pm_card_visa`: a checkout's PaymentIntent carries `setup_future_usage=off_session` and a
 * customer, so Stripe attaches the method at confirmation — and shared test PaymentMethods may not
 * be attached to a Customer. A token-derived method may, which makes this the only server-side
 * confirm that exercises the same intent shape a browser would.
 */
export async function testCardMethod(token = "tok_visa"): Promise<string> {
  const method = await stripeApi<{ id: string }>("POST", "/v1/payment_methods", {
    type: "card",
    "card[token]": token,
  });
  return method.id;
}

/**
 * Pays a prepared PaymentIntent the way a browser would, without a browser.
 *
 * Used for SEEDING — opening a round, or standing up a rival bid — where the point of the spec is
 * somewhere else. The one spec that is about the card box drives Stripe's real iframe instead.
 */
export async function payIntentServerSide(intentId: string): Promise<StripeIntent> {
  const method = await testCardMethod();
  return stripeApi<StripeIntent>("POST", `/v1/payment_intents/${intentId}/confirm`, {
    payment_method: method,
    return_url: `${CHECKOUT_WEB}/pay/return`,
  });
}

/** Stripe's signature scheme: `t=<unix>,v1=HMAC-SHA256(secret, "<t>.<raw body>")`. */
export async function stripeSignature(
  secret: string,
  body: string,
  at = Math.floor(Date.now() / 1000),
): Promise<string> {
  const { createHmac } = await import("node:crypto");
  const mac = createHmac("sha256", secret).update(`${at}.${body}`).digest("hex");
  return `t=${at},v1=${mac}`;
}

/** What the webhook route answered. */
export type DeliveryAnswer = {
  readonly status: number;
  readonly body: { outcome?: string; replay?: boolean; error?: string; retry?: boolean };
};

/**
 * Delivers one event to the API's webhook route, signed as Stripe signs.
 *
 * The Stripe CLI can forward real deliveries and is installed on this machine, but a suite that
 * needs an interactive `stripe listen` cannot run unattended. Signing here is not a shortcut past
 * the verifier — it produces the same header over the same bytes, so the verifier, the delivery
 * guard and the read-back at the rail all run exactly as they do in production. What it does not
 * prove is that Stripe's dashboard is pointed at the right URL, which is a deployment fact and is
 * recorded as such (§5.1).
 */
export async function deliverEvent(
  event: Record<string, unknown>,
  options: {
    readonly secret?: string;
    readonly route?: string;
    readonly at?: number;
    readonly tamper?: (body: string) => string;
  } = {},
): Promise<DeliveryAnswer> {
  const signedBody = JSON.stringify(event);
  const secret = options.secret ?? webhookSecret();
  const signature = await stripeSignature(secret, signedBody, options.at);
  // The signature is computed over the body as SENT unless a caller deliberately alters it after
  // signing — which is how the tamper control proves the verifier is load-bearing.
  const sentBody = options.tamper ? options.tamper(signedBody) : signedBody;
  if (options.tamper && sentBody === signedBody) {
    // A tamper that changed nothing sends a correctly-signed body, and the spec asserting a `400`
    // would then be asserting that the endpoint refuses VALID deliveries — passing for a reason
    // opposite to the one it names, the day somebody renames the field it edits.
    throw new Error(
      "the tamper left the body identical, so this delivery is correctly signed and proves the " +
        "opposite of what the caller intended. Check the substring it edits still occurs.",
    );
  }
  const response = await fetch(`${CHECKOUT_API}${options.route ?? "/v1/webhooks/stripe"}`, {
    method: "POST",
    headers: { "content-type": "application/json", "stripe-signature": signature },
    body: sentBody,
  });
  const text = await response.text();
  let body: DeliveryAnswer["body"] = {};
  try {
    body = JSON.parse(text) as DeliveryAnswer["body"];
  } catch {
    body = { error: text };
  }
  return { status: response.status, body };
}

/** A Stripe-shaped event id. Real deliveries carry one, and the parser insists on the prefix. */
export function eventId(): string {
  return `evt_${randomBytes(12).toString("hex")}`;
}

/**
 * Builds and delivers the event Stripe would send for the CURRENT state of a real PaymentIntent.
 *
 * The object is fetched from Stripe rather than invented, so the handler meets the field names and
 * shapes the real API produces. The type is chosen from the intent's own status, because that is
 * what Stripe does: a manual-capture intent that has been confirmed emits
 * `amount_capturable_updated`, an automatic one emits `succeeded`.
 */
export async function deliverIntentEvent(
  intentId: string,
  overrides: { readonly type?: string; readonly id?: string } = {},
): Promise<DeliveryAnswer> {
  const intent = await readIntent(intentId);
  const type =
    overrides.type ??
    {
      requires_capture: "payment_intent.amount_capturable_updated",
      succeeded: "payment_intent.succeeded",
      canceled: "payment_intent.canceled",
      requires_payment_method: "payment_intent.payment_failed",
    }[intent.status];
  if (!type) {
    throw new Error(
      `payment intent ${intentId} is \`${intent.status}\`, which this helper has no event type ` +
        "for. Name one explicitly rather than guessing — an invented type is an unhandled event.",
    );
  }
  return deliverEvent({
    id: overrides.id ?? eventId(),
    object: "event",
    api_version: "2024-06-20",
    created: Math.floor(Date.now() / 1000),
    type,
    data: { object: intent },
  });
}

/**
 * The checkout suite's `test`, which refuses to run against the wrong stack.
 *
 * The auto fixture is the guard for the one assumption this file makes — that the environment
 * pinned in the config reached the worker process. Without it, a failure to inherit would leave
 * every helper talking to the fake stack on 8890 while the browser drove 8893, and the symptoms
 * would be missing listings and 402s: a description of the product, not of the harness.
 */
export const test = base.extend<{ stackIsTheCheckoutStack: boolean }>({
  stackIsTheCheckoutStack: [
    // Playwright PARSES the first parameter to work out which fixtures this one depends on, and it
    // refuses a plain identifier outright: "First argument must use the object destructuring
    // pattern". So the empty pattern is not sloppiness — it is how the framework is told "this
    // depends on nothing". Taking the linter's autofix here produced a harness that threw at load,
    // and only the wide run caught it.
    // biome-ignore lint/correctness/noEmptyPattern: see above — the framework requires it.
    async ({}, use) => {
      const { API } = await import("../helpers");
      const { E2E_DB } = await import("../global-setup");
      expect(
        API,
        "the checkout specs must address the checkout stack; `pinStack()` did not reach this worker",
      ).toBe(CHECKOUT_API);
      expect(E2E_DB, "the checkout specs must use the checkout database").toBe(CHECKOUT_DB);
      expect(
        process.env[WEBHOOK_SECRET_ENV],
        "the endpoint secret the API was booted with must be readable here, or no signed delivery " +
          "this suite makes can verify",
      ).toBeTruthy();
      await use(true);
    },
    { auto: true },
  ],
});

export { expect } from "@playwright/test";

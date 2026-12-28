// SPDX-License-Identifier: Apache-2.0
/**
 * Boots the checkout stack: the same three processes, wired to a **real Stripe TEST-mode rail**.
 *
 * The differences from the fake stack are exactly four, and each one is load-bearing:
 *
 *  - `EVER_NOW_RAIL=stripe` on **both** the API and the worker. Both, because the rail is stamped on
 *    every ledger entry and the worker is asked to capture a payment the API prepared; a
 *    deployment where the two disagree is one the ledger cannot describe.
 *  - **No `EVER_NOW_DEMO_MODE`.** That is what shuts the direct money lanes (`402`), which is the
 *    launch posture and the reason the checkout exists. It is also why the existing specs cannot
 *    run here: they seed by POSTing bids and claims straight at the money lanes.
 *  - The **endpoint secret is minted per run** and handed to the API, so the specs can sign
 *    deliveries the verifier accepts. A `STRIPE_WEBHOOK_SECRET` already in the environment
 *    belongs to some other endpoint and is deliberately not used.
 *  - Its **own database and ports**, because a live worker sharing either with another stack
 *    claims its jobs.
 *
 * # Without a key
 *
 * Nothing is booted and the specs skip, loudly and by name (`e2e/checkout/skip-notice.ts`). Test-
 * mode credentials are deliberately not on the CI runners, and a gate that is red on every run
 * stops being read — the same trade `payments-stripe/tests/stripe_test_mode.rs` makes.
 *
 * # The keys
 *
 * Read from the environment. Source them first from a local, git-ignored file; they are never
 * written into this repository:
 *
 * ```sh
 * set -a; . ./.env.stripe-test; set +a
 * pnpm --filter @ever-now/web exec playwright test --config playwright.checkout.config.ts
 * ```
 */

import pg from "pg";
import { bootStack, type StackPosture } from "../global-setup";
import { announceSkip } from "./skip-notice";
import {
  CHECKOUT_API,
  CHECKOUT_API_PORT,
  CHECKOUT_DB,
  CHECKOUT_WEB,
  CHECKOUT_WEB_PORT,
  connectWebhookSecret,
  hasStripeCredentials,
  PLATFORM_ENTITY,
  pinStack,
  stripePublishableTestKey,
  stripeTestKey,
  webhookSecret,
} from "./stack";

/**
 * Creates the stack's database if this machine has never run the suite.
 *
 * A create, never a drop: nothing here removes a database, and a dirty one is upgraded by the
 * API's own migrations at boot exactly as `ever_now_e2e` is. Every spec seeds a unique seller, so a
 * rerun against yesterday's rows is correct rather than merely tolerable.
 */
async function ensureDatabase(url: string): Promise<void> {
  const target = new URL(url);
  const name = target.pathname.replace(/^\//, "");
  const admin = new URL(url);
  admin.pathname = "/postgres";
  const client = new pg.Client({ connectionString: admin.toString() });
  await client.connect();
  try {
    const existing = await client.query("SELECT 1 FROM pg_database WHERE datname = $1", [name]);
    if (existing.rowCount === 0) {
      // The name comes from this file, not from a caller, so the interpolation is a constant —
      // and an identifier cannot be a bind parameter in CREATE DATABASE anyway.
      await client.query(`CREATE DATABASE "${name.replace(/"/g, '""')}"`);
      console.log(`[checkout-e2e] created database ${name}`);
    }
  } finally {
    await client.end();
  }
}

/** The checkout stack, as `bootStack` wants it. */
function posture(): StackPosture {
  const secret = stripeTestKey();
  const publishable = stripePublishableTestKey();
  if (!secret || !publishable) throw new Error("no Stripe test credentials — checked by caller");
  const stripeEnv = {
    EVER_NOW_RAIL: "stripe",
    EVER_NOW_PLATFORM_ENTITY: PLATFORM_ENTITY,
    STRIPE_SECRET_KEY: secret,
  };
  return {
    label: "checkout-",
    api: CHECKOUT_API,
    apiPort: CHECKOUT_API_PORT,
    web: CHECKOUT_WEB,
    webPort: CHECKOUT_WEB_PORT,
    db: CHECKOUT_DB,
    apiEnv: {
      ...stripeEnv,
      // Served to the browser in the intents response; never baked into a web asset.
      STRIPE_PUBLISHABLE_KEY: publishable,
      // The two endpoint secrets. The API holds them; the specs sign with the same values.
      STRIPE_WEBHOOK_SECRET: webhookSecret(),
      STRIPE_CONNECT_WEBHOOK_SECRET: connectWebhookSecret(),
    },
    // The worker gets the secret key and nothing else: it captures, releases and refunds, and it
    // never receives a notification, so an endpoint secret there would be a credential with no use.
    workerEnv: stripeEnv,
    seed: seedPlan(),
  };
}

/**
 * The corpus this stack starts with, which depends on what is going to be run against it.
 *
 * **Default (the checkout specs only): a small corpus with NO bids.** The seeder writes auction
 * rounds and their `auction.close` jobs straight into the database, with ledger holds that have no
 * `ever_now_rail_call` behind them. Under a real rail the worker picks those closes up, cannot resolve
 * the prerequisite movement, and parks — two thousand times. Nothing reaches Stripe (the
 * prerequisite is unresolved before any call is made), but it is a great deal of churn for a
 * folder of specs that seeds every seller it uses.
 *
 * **`EVER_NOW_E2E_SCOPE=all`: the same corpus the fake stack gets.** That run exists to MEASURE the
 * existing suite against this posture, and a measurement taken against a different corpus would
 * report board specs failing for a reason that has nothing to do with the rail — which is exactly
 * the confusion the measurement is meant to remove.
 */
function seedPlan(): readonly string[] {
  return process.env.EVER_NOW_E2E_SCOPE === "all"
    ? ["--profiles", "500", "--tags", "50", "--claims", "1000", "--bids", "2000"]
    : ["--profiles", "20", "--tags", "8", "--claims", "40", "--bids", "0"];
}

export default async function checkoutGlobalSetup() {
  // Idempotent, and normally already done by the config's module body. Repeated here because a
  // global setup that silently depends on its config having run is a global setup that breaks the
  // day somebody points a different config at it.
  pinStack();
  if (!hasStripeCredentials()) {
    announceSkip();
    return async () => {};
  }
  await ensureDatabase(CHECKOUT_DB);
  return bootStack(posture());
}

// SPDX-License-Identifier: Apache-2.0
/**
 * The checkout e2e configuration: real Chromium, real Stripe TEST mode, real webhooks.
 *
 * # Why a second config rather than a second project
 *
 * Playwright's `globalSetup` is a config-level option — `TestProject` has no equivalent — so two
 * projects inside one config share one setup. These two postures cannot: one boots a fake rail in
 * demo mode on 8890/8891, the other a Stripe rail with the direct money lanes shut on 8892/8893,
 * and each needs its own database and its own process environment. A second config states that
 * honestly; a shared one would need a setup that booted both stacks on every ordinary run.
 *
 * It also keeps `check-e2e-run.mjs` meaningful for the main suite. That checker refuses a report
 * containing ANY skipped test, which is right: this repository has no intentional skips. The
 * checkout suite has exactly one — the whole of it, when the machine has no Stripe key — so
 * folding it into the main report would have made a keyless run indistinguishable from a broken
 * one. Separate reports, separate verdicts.
 *
 * # Scope
 *
 * By default this runs `e2e/checkout/` — the specs that need a real rail. `EVER_NOW_E2E_SCOPE=all`
 * widens it to the whole of `e2e/`, which is how the existing suite gets MEASURED against this
 * posture. That measurement is expected to be substantially red and it is not a gate: under a real
 * rail `POST /v1/sellers/{s}/bids` and `POST /v1/tags/{t}/claims` answer `402` by design (D83, and
 * `crates/api/tests/checkout_required.rs` proves it), and almost every existing spec seeds itself
 * through one of those two lanes. The knob exists so that claim can be a number somebody ran
 * rather than a sentence somebody wrote.
 *
 * # Running it
 *
 * ```sh
 * set -a; . ./.env.stripe-test; set +a
 * pnpm --filter @ever-now/web exec playwright test --config playwright.checkout.config.ts
 * ```
 */

import { defineConfig, devices } from "@playwright/test";
import { CHECKOUT_WEB, pinStack } from "./e2e/checkout/stack";

// FIRST, before `defineConfig` and before Playwright forks a worker. `helpers.ts` addresses the
// stack through environment variables that `../global-setup` reads at import time, and the worker
// processes inherit this process's environment — so this call is what points the whole suite at
// 8892/8893 and the checkout database. `e2e/checkout/stack.ts` asserts it arrived, because an
// inheritance that silently failed would leave specs seeding one stack and asking the other.
pinStack();

/** Which tests this posture runs. See the module doc: `all` is a measurement, not a gate. */
const SCOPE = process.env.EVER_NOW_E2E_SCOPE === "all" ? "./e2e" : "./e2e/checkout";

export default defineConfig({
  testDir: SCOPE,
  globalSetup: "./e2e/checkout/global-setup",
  // Determinism is the point here even more than in the main suite: every retry of a money spec
  // is a second real payment at Stripe, and a flake that passes on retry is a payment path nobody
  // can reason about.
  retries: 0,
  fullyParallel: true,
  // Half the main suite's workers. Each spec here makes several round trips to api.stripe.com,
  // and the address rate limit on `POST /v1/checkout/intents` is five per address per fifteen
  // minutes — comfortable per spec, but only because a spec's emails are unique to it.
  workers: 2,
  // Stripe's API, Stripe's iframe, and a webhook round trip all sit inside a single test here.
  timeout: 120_000,
  expect: {
    // The Payment Element loads Stripe's script and then its own iframes; on a cold cache that is
    // seconds rather than milliseconds, and `checkout.js` itself waits 8 s before offering the
    // fallback. Anything shorter would turn a slow network into a product defect.
    timeout: 20_000,
  },
  forbidOnly: !!process.env.CI,
  // Its own report, so `check-e2e-run.mjs --report …` can be pointed at either posture and neither
  // verdict is read from the other's evidence.
  reporter: [["list"], ["json", { outputFile: "test-results/checkout-report.json" }]],
  use: {
    baseURL: CHECKOUT_WEB,
    trace: "retain-on-failure",
    ...devices["Desktop Chrome"],
  },
});

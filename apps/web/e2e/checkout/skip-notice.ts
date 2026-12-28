// SPDX-License-Identifier: Apache-2.0
/**
 * What this suite says when it cannot run.
 *
 * A skipped test is a test that did not run, and the only thing worse than a suite that skips is a
 * suite that skips quietly — `check-e2e-run.mjs` exists in this repository because a green tick
 * over an unexecuted run is indistinguishable from a pass. So the absence is announced by NAME:
 * what would have been proved, and the one command that would prove it.
 *
 * The notice is printed once by the global setup (where it reaches the operator before the run
 * starts) and the specs themselves carry a `test.skip` reason that repeats the cause, so a reader
 * of the report is not left inferring it from an empty list.
 */

/** The one variable the whole suite hangs on, and the file that holds it on this machine. */
export const KEY_ENV = "STRIPE_SECRET_TEST_KEY";
export const PUBLISHABLE_ENV = "STRIPE_PUBLISHABLE_TEST_KEY";

/** Why each spec exists, so the notice says what is NOT being proved rather than merely that. */
const WHAT_IS_NOT_PROVED = [
  "element-bid — a signed-out visitor pays with Stripe's real Payment Element and the webhook, not the browser, places the bid",
  "claim-and-activation — a rank claim and D93's $5 activation SKU each mint an account through a real payment",
  "release-and-capture — an outbid buyer's PaymentIntent is CANCELED at Stripe, and the winner's is captured to `succeeded`",
  "hosted-fallback — D83's fallback is triggered deliberately, the Element's payment is voided at Stripe, and the session converges on the same checkout",
  "replay — one event delivered twice books once, with a control that shows the guard is what stops the second",
];

/** The reason attached to every skipped spec, so the report carries the cause. */
export const SKIP_REASON =
  `${KEY_ENV} / ${PUBLISHABLE_ENV} are not set, so there is no Stripe TEST-mode rail to run ` +
  "against. This suite is not a mock: without the keys there is nothing to prove.";

/** Prints the absence, once, where an operator will see it. */
export function announceSkip(): void {
  console.error(
    [
      "",
      "════════════════════════════════════════════════════════════════════════",
      `SKIPPED: the checkout e2e suite did not run — ${KEY_ENV} is not set.`,
      "",
      "What is therefore NOT proved by this run:",
      ...WHAT_IS_NOT_PROVED.map((line) => `  · ${line}`),
      "",
      "To run it (the keys are never written into this repository):",
      "  set -a; . ./.env.stripe-test; set +a",
      "  pnpm --filter @ever-now/web exec playwright test --config playwright.checkout.config.ts",
      "════════════════════════════════════════════════════════════════════════",
      "",
    ].join("\n"),
  );
}

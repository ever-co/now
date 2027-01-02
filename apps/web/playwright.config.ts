// SPDX-License-Identifier: Apache-2.0
import { defineConfig, devices } from "@playwright/test";

/**
 * E2E configuration: real Chromium against a real stack.
 *
 * The suite boots its OWN API + worker + SSR server on dedicated ports (see
 * `e2e/global-setup.ts`) against the local dev Postgres, so a run never depends on — or
 * collides with — whatever else is running on this machine. Every test seeds its own unique
 * seller, which is what makes the suite rerunnable against a dirty database.
 */
export default defineConfig({
  testDir: "./e2e",
  // `e2e/checkout/` belongs to the OTHER posture and is run by `playwright.checkout.config.ts`.
  // Excluded here rather than left to be skipped: those specs need a real Stripe rail and a stack
  // this setup never boots, so under this config they are not "skipped tests" — they are tests
  // that do not apply, and `check-e2e-run.mjs` is right to refuse a report containing skips.
  testIgnore: "checkout/**",
  globalSetup: "./e2e/global-setup",
  // Determinism is the point: a test that needs a retry is a test that is wrong.
  retries: 0,
  // Every test owns its own seller, so files can run in parallel without sharing state.
  fullyParallel: true,
  // Parallelism is bounded by the STACK, not by the tests. The suite boots one API, one worker,
  // one SSR server and one Postgres and drives them all from the same machine; in CI that machine
  // is a 2-vCPU hosted runner. Four workers on two cores oversubscribed it, and the symptom was
  // never a wrong test: it was the SSR read of a just-committed write losing a race it cannot
  // lose on an idle box -- a dropped socket, a sale not yet rendered, a canonical not yet the
  // market's -- landing on a different test each run. Matching the core count is what makes the
  // suite's `retries: 0` honest there. A developer's machine keeps four.
  workers: process.env.CI ? 2 : 4,
  // A limit against a test that hangs, not a speed budget: those are measured on their own. A busy CI
  // machine needs longer for the same steps, so it gets the minute the staff desk's suite has.
  timeout: process.env.CI ? 60_000 : 30_000,
  expect: {
    // SSE latency budget: outbox dispatcher polls at 250 ms + stream flush window 250 ms.
    // 10 s is generous headroom over that, not a sleep — expect() returns the moment it passes.
    timeout: 10_000,
  },
  // `test.only` narrows a run to one test and still exits 0. Committed by accident it turns the
  // whole suite into a single green tick that proves nothing, and it looks exactly like a pass.
  // Refused in CI, allowed locally, because narrowing a run is how anybody debugs one.
  forbidOnly: !!process.env.CI,
  // The list reporter is for a person; the JSON one is the evidence. A run that silently executed
  // fewer tests than it listed is indistinguishable from a run that passed, so `tools/check-e2e-run.mjs`
  // compares the two and the file has to EXIST for it to say anything at all.
  reporter: [["list"], ["json", { outputFile: "test-results/report.json" }]],
  use: {
    // The SAME variable `e2e/global-setup.ts` boots the stack from, with the same default. It was
    // a literal, so setting `E2E_WEB_URL` moved the SSR server and left every `page.goto("/…")`
    // pointing at 8891 — the stack under test and the stack under the browser were two different
    // things, and on a machine with nothing on 8891 that reads as a suite-wide connection failure.
    baseURL: process.env.E2E_WEB_URL ?? "http://127.0.0.1:8891",
    trace: "retain-on-failure",
    ...devices["Desktop Chrome"],
  },
});

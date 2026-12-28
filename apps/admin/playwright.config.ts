// SPDX-License-Identifier: Apache-2.0
import { defineConfig, devices } from "@playwright/test";

/**
 * E2E configuration for the staff desk: real Chromium against a real stack.
 *
 * The suite boots its OWN API and SSR server on dedicated ports (8894/8895) against its own
 * database, so a run never depends on — or collides with — whatever else is on this machine. Every
 * test mints its own staff account, which is what makes the suite rerunnable against a dirty
 * database.
 *
 * `workers: 1`, unlike `apps/web`. Not caution: two tests enrolling second factors at the same
 * time share the API's per-account failure counter only if they share an account (they do not),
 * but they DO share the appeals and moderation queues, which are global lists this suite asserts
 * the emptiness of. A parallel run would make "the queue is empty" depend on scheduling.
 */
export default defineConfig({
  testDir: "./e2e",
  globalSetup: "./e2e/global-setup",
  // Determinism is the point: a test that needs a retry is a test that is wrong.
  retries: 0,
  fullyParallel: false,
  workers: 1,
  timeout: 60_000,
  expect: { timeout: 10_000 },
  // `test.only` narrows a run to one test and still exits 0. Committed by accident it turns the
  // whole suite into a single green tick that proves nothing, and it looks exactly like a pass.
  forbidOnly: !!process.env.CI,
  // The list reporter is for a person; the JSON one is the evidence. A run that silently executed
  // fewer tests than it listed is indistinguishable from a run that passed.
  reporter: [["list"], ["json", { outputFile: "test-results/report.json" }]],
  use: {
    baseURL: "http://127.0.0.1:8895",
    trace: "retain-on-failure",
    ...devices["Desktop Chrome"],
  },
});

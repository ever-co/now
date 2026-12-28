#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * The e2e-run check refuses the reports it is supposed to refuse.
 *
 * This test exists because the check did not have one, and an adversarial audit found two ways to
 * hand it a report of a suite that never ran and be told "✓ 80". Both are here as cases, by name.
 * A guard with no test is a guard nobody has ever seen fire; the whole value of this file is that
 * every refusal below has been observed refusing.
 *
 * Each case takes a HEALTHY pair of fixtures and breaks exactly one thing, which is the discipline
 * this project keeps for red proofs: the difference between a passing and a failing run is the
 * defect and nothing else. The last case is the control — a legitimate flag that must NOT be
 * refused — because a check that rejects every input would satisfy every other case here while
 * being useless in CI.
 *
 * Run: node --test tools/check-e2e-run.test.mjs
 */

import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import test from "node:test";

const CHECKER = path.join(import.meta.dirname, "check-e2e-run.mjs");

/** A spec as Playwright reports it, with one test that passed. */
function spec(n) {
  return {
    title: `a listed test number ${n}`,
    ok: true,
    tags: [],
    id: `spec-${n}`,
    file: "e2e/example.spec.ts",
    line: 10 + n,
    column: 1,
    tests: [
      {
        timeout: 30000,
        annotations: [],
        expectedStatus: "passed",
        projectId: "",
        projectName: "",
        status: "expected",
        results: [{ workerIndex: 0, status: "passed", duration: 12, errors: [], retry: 0 }],
      },
    ],
  };
}

/** A manifest and a report that agree, describing a run of `count` tests that all executed. */
function healthy(count = 8) {
  const specs = Array.from({ length: count }, (_, n) => spec(n));
  const manifest = {
    config: { argv: ["node", "cli.js", "test", "--list", "--reporter=json"], shard: null },
    suites: [{ title: "e2e/example.spec.ts", specs, suites: [] }],
  };
  const report = {
    config: { argv: ["node", "cli.js", "test"], shard: null, forbidOnly: true },
    suites: [{ title: "e2e/example.spec.ts", specs, suites: [] }],
    errors: [],
    stats: { expected: count, unexpected: 0, flaky: 0, skipped: 0 },
  };
  // Deep-copy so a case that mutates the report cannot reach through into the manifest.
  return JSON.parse(JSON.stringify({ manifest, report }));
}

/** Write a fixture pair to a fresh directory and run the real checker over it. */
function check({ manifest, report }, { omitReport = false, env = {} } = {}) {
  const dir = mkdtempSync(path.join(tmpdir(), "ever-now-e2e-check-"));
  const manifestPath = path.join(dir, "manifest.json");
  const reportPath = path.join(dir, "report.json");
  writeFileSync(manifestPath, JSON.stringify(manifest));
  if (!omitReport) writeFileSync(reportPath, JSON.stringify(report));

  const run = spawnSync(
    process.execPath,
    [CHECKER, "--manifest", manifestPath, "--report", reportPath],
    { encoding: "utf8", env: { ...process.env, CI: "", ...env } },
  );
  return { code: run.status, out: `${run.stdout}${run.stderr}` };
}

function refuses(name, wreck, expected) {
  test(`refuses a report where ${name}`, () => {
    const fixtures = healthy();
    wreck(fixtures);
    const { code, out } = check(fixtures);
    assert.equal(code, 1, `expected a refusal, got exit ${code}:\n${out}`);
    assert.match(out, expected);
  });
}

test("accepts a run in which every listed test executed", () => {
  const { code, out } = check(healthy());
  assert.equal(code, 0, `expected acceptance, got exit ${code}:\n${out}`);
  assert.match(out, /✓ the suite ran every test it listed: 8 listed/);
});

// The audit's first false green: the v1 check compared spec IDS, and a skipped spec is still
// present, so rewriting every result to "skipped" printed "✓ 80" for a suite that ran nothing.
refuses(
  "every result was skipped — the audit's first false green",
  ({ report }) => {
    for (const spec of report.suites[0].specs)
      for (const test of spec.tests) {
        test.status = "skipped";
        for (const result of test.results) result.status = "skipped";
      }
    report.stats = { expected: 0, unexpected: 0, flaky: 0, skipped: 8 };
  },
  /produced no result|declares 8 skipped/,
);

// The audit's second false green: narrow the run AND the list identically and every comparison
// agrees on the subset. Only the argv can see it.
refuses(
  "the run and the list were both narrowed to one file — the audit's second false green",
  ({ manifest, report }) => {
    manifest.config.argv = ["node", "cli.js", "test", "--list", "e2e/one.spec.ts"];
    report.config.argv = ["node", "cli.js", "test", "e2e/one.spec.ts"];
  },
  /narrowed at the command line/,
);

refuses(
  "a listed spec is absent from the report",
  ({ report }) => report.suites[0].specs.pop(),
  /never ran/,
);

refuses(
  "a test is present but its results array is empty",
  ({ report }) => {
    report.suites[0].specs[0].tests[0].results = [];
  },
  /produced no result/,
);

refuses(
  "a test was interrupted rather than run",
  ({ report }) => {
    report.suites[0].specs[0].tests[0].results[0].status = "interrupted";
  },
  /produced no result/,
);

refuses(
  "the summary and the tree disagree on how many tests there were",
  ({ report }) => {
    report.stats.expected = 5;
  },
  /summary counts 5/,
);

refuses(
  "the summary declares an intentional skip",
  ({ report }) => {
    report.stats = { expected: 7, unexpected: 0, flaky: 0, skipped: 1 };
  },
  /declares 1 skipped/,
);

refuses(
  "the run was filtered with --grep",
  ({ report }) => {
    report.config.argv = ["node", "cli.js", "test", "--grep", "canonical"];
  },
  /narrowed at the command line/,
);

refuses(
  "the run was sharded",
  ({ report }) => {
    report.config.shard = { current: 1, total: 4 };
  },
  /sharded/,
);

refuses(
  "the report carries no stats block at all",
  ({ report }) => {
    delete report.stats;
  },
  /no `stats` block/,
);

refuses(
  "the manifest lists nothing",
  ({ manifest }) => {
    manifest.suites = [];
  },
  /lists no tests at all/,
);

test("refuses a run whose report is missing entirely", () => {
  const { code, out } = check(healthy(), { omitReport: true });
  assert.equal(code, 1, `expected a refusal, got exit ${code}:\n${out}`);
  assert.match(out, /missing or unreadable/);
});

test("refuses a CI run with forbidOnly off, so a committed test.only cannot hide", () => {
  const fixtures = healthy();
  fixtures.report.config.forbidOnly = false;
  const { code, out } = check(fixtures, { env: { CI: "true" } });
  assert.equal(code, 1, `expected a refusal, got exit ${code}:\n${out}`);
  assert.match(out, /forbidOnly/);
});

// THE CONTROL. Every case above proves the check says no; without this one they would all be
// satisfied by a check that says no to everything, which would fail CI on every honest run.
test("accepts flags that do not narrow the suite", () => {
  const fixtures = healthy();
  fixtures.report.config.argv = [
    "node",
    "cli.js",
    "test",
    "--reporter=json",
    "--workers",
    "4",
    "--timeout",
    "30000",
  ];
  const { code, out } = check(fixtures);
  assert.equal(
    code,
    0,
    `a reporter/workers/timeout flag is not a filter, but got exit ${code}:\n${out}`,
  );
});

#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * The e2e suite ran every test it has, and the proof of that exists.
 *
 * A green Playwright job answers "did anything fail", which is a weaker question than the one CI is
 * actually asked: did the suite RUN. A spec file that throws while loading, a stray filter, a worker
 * that dies between tests, a committed `test.only` — each produces a run that executes a fraction of
 * the suite and exits 0. `forbidOnly` in the config closes the last of those; this closes the rest,
 * by comparing what Playwright LISTED against what it REPORTED running.
 *
 * The comparison is deliberately not a hand-maintained number. A floor somebody has to raise every
 * time they add a spec is a floor that drifts below the truth within a week and then silently
 * accepts a suite half its size — the same class of defect this check exists to prevent.
 *
 * # Presence is not execution
 *
 * A check that compares spec IDS and nothing else lets false greens through: rewrite every result
 * to `"skipped"` and it still prints "✓ 80", because a skipped spec is still PRESENT in the
 * report. That is the failure mode this check exists to prevent, arriving through a side door. A
 * suite that lists eighty tests, skips all eighty, and exits 0 is exactly the "ran a fraction and
 * exited 0" case, and the check must not bless it.
 *
 * So presence is the first of three questions, not the only one:
 *
 *   1. is every listed spec PRESENT in the report            (a spec that vanished)
 *   2. did every present spec produce a real RESULT           (a spec that was skipped past)
 *   3. does the report's own summary AGREE with its tree      (a doctored or truncated report)
 *
 * The third exists because the first two both walk `suites`, so a report whose tree was rewritten
 * would satisfy them by construction. `stats` is computed by Playwright over the same run; when the
 * two disagree, the file is not a faithful record of a run and no verdict can be read from it.
 *
 * # The absent-report case is a failure, not a skip
 *
 * If the report is missing the honest verdict is "no evidence", and a check that shrugs at no
 * evidence is worse than no check: it reports success for a run that may not have happened. So a
 * missing or unreadable report fails here, and so does one with no `stats`.
 *
 * Usage: node tools/check-e2e-run.mjs [--report <path>] [--manifest <path>]
 */

import { readFileSync } from "node:fs";
import path from "node:path";
import process from "node:process";

const WEB = path.join(import.meta.dirname, "..", "apps", "web");

function arg(name, fallback) {
  const at = process.argv.indexOf(name);
  return at === -1 ? fallback : process.argv[at + 1];
}

const reportPath = arg("--report", path.join(WEB, "test-results", "report.json"));
const manifestPath = arg("--manifest", path.join(WEB, "test-results", "manifest.json"));

function read(what, where) {
  try {
    return JSON.parse(readFileSync(where, "utf8"));
  } catch (error) {
    console.error(
      `✗ the ${what} is missing or unreadable at ${where}: ${error.message}\n` +
        "  That is a failure rather than a skip. Without it this check cannot tell a suite that\n" +
        "  passed from a suite that never ran, and reporting success for the second is the exact\n" +
        "  thing it exists to prevent.",
    );
    process.exit(1);
  }
}

/**
 * Walk the spec tree once. A Playwright JSON report and a `--list` manifest nest identically, so the
 * same walk serves both; only the report carries results.
 *
 * The id lives on the SPEC, not on the test beneath it, and keying on anything else quietly
 * under-counts: `file:line` looks unique until you meet a spec declared inside a loop, where every
 * iteration shares the line its `test()` call sits on. This suite has eleven such — keyed on
 * `file:line`, 74 collapse into 63, and because BOTH sides collapse equally it still reports
 * success, which would let up to eleven tests vanish from a run without a word.
 *
 * The title is in the fallback for that reason: a loop varies the title even when it cannot vary
 * the line.
 */
function specs(root) {
  const found = [];
  const walk = (suites) => {
    for (const suite of suites ?? []) {
      for (const spec of suite.specs ?? []) {
        found.push({
          id: spec.id ?? `${spec.file}:${spec.line}:${spec.title}`,
          where: `${spec.file}:${spec.line}`,
          title: spec.title,
          tests: spec.tests ?? [],
        });
      }
      walk(suite.suites);
    }
  };
  walk(root.suites);
  return found;
}

/**
 * A spec RAN if at least one of its tests reached a real outcome.
 *
 * `skipped` and `interrupted` are the two statuses that mean the body never got to finish, and they
 * are the two a doctored or half-dead run produces. Everything else — passed, failed, timedOut —
 * means the test executed, and a failure is emphatically "ran": Playwright's own non-zero exit is
 * what reports that, not this check. Retries make `results` a list, so a flaky test that eventually
 * passed counts once, correctly.
 *
 * An empty `results` array is the subtlest of these: a test that is present, un-skipped, and never
 * ran at all.
 */
const DID_NOT_EXECUTE = new Set(["skipped", "interrupted"]);

function ran(spec) {
  return spec.tests.some((test) =>
    (test.results ?? []).some((result) => !DID_NOT_EXECUTE.has(result.status)),
  );
}

// ── self-test ────────────────────────────────────────────────────────────────────────────────
//
// Every other checker in tools/ proves it can fail via `--self-test`, and preflight runs that flag
// on each. This one keeps the same call shape but delegates to a sibling file: its cases need
// doctored report FIXTURES rather than doctored strings, and fifteen of them read far better with
// `node --test` naming each refusal than they would inlined here. The flag is what preflight knows
// about; where the fixtures live is this file's business.
if (process.argv.includes("--self-test")) {
  const { spawnSync } = await import("node:child_process");
  const suite = path.join(import.meta.dirname, "check-e2e-run.test.mjs");
  const run = spawnSync(process.execPath, ["--test", suite], { stdio: "inherit" });
  process.exit(run.status ?? 1);
}

const manifest = read("test manifest", manifestPath);
const report = read("test report", reportPath);

const listed = specs(manifest);
const reported = specs(report);
const reportedById = new Map(reported.map((spec) => [spec.id, spec]));

if (listed.length === 0) {
  console.error("✗ the manifest lists no tests at all — the suite did not even enumerate.");
  process.exit(1);
}

// 1. Presence.
const missing = listed.filter((spec) => !reportedById.has(spec.id));
if (missing.length > 0) {
  console.error(
    `✗ the suite listed ${listed.length} test(s) and reported ${reported.length}: ` +
      `${missing.length} never ran.\n` +
      "  A run that executes a subset and exits 0 is indistinguishable from a run that passed.\n" +
      "  Look for a spec file that threw while loading, a filter left on the command, or a worker\n" +
      "  that died — not for a failing assertion, because there is not one.\n" +
      missing
        .slice(0, 10)
        .map((spec) => `    absent: ${spec.where} — ${spec.title}`)
        .join("\n"),
  );
  process.exit(1);
}

// 2. Execution. Presence without a result is the false green an audit reproduced against v1.
const inert = listed.map((spec) => reportedById.get(spec.id)).filter((spec) => !ran(spec));
if (inert.length > 0) {
  console.error(
    `✗ ${inert.length} of ${listed.length} test(s) are in the report but produced no result: they\n` +
      "  were skipped, interrupted, or never executed. Presence in the report is not execution —\n" +
      "  this suite declares no intentional skips, so a skip here means a worker died, a fixture\n" +
      "  threw in setup, or a `test.skip` was committed. If a skip is ever deliberate, declare it\n" +
      "  here rather than teaching this check to shrug.\n" +
      inert
        .slice(0, 10)
        .map((spec) => `    inert: ${spec.where} — ${spec.title}`)
        .join("\n"),
  );
  process.exit(1);
}

// 3. The report agrees with itself. Both checks above walk `suites`; a rewritten tree satisfies them
// by construction, and only an independently-computed total can notice that.
const stats = report.stats;
if (!stats || typeof stats.expected !== "number") {
  console.error(
    "✗ the report carries no `stats` block, so its own summary cannot be compared against its\n" +
      "  tree. Without that agreement the file is not evidence of a run.",
  );
  process.exit(1);
}

const counted =
  (stats.expected ?? 0) + (stats.unexpected ?? 0) + (stats.flaky ?? 0) + (stats.skipped ?? 0);
if (counted !== listed.length) {
  console.error(
    `✗ the report's own summary counts ${counted} test(s) but the suite listed ${listed.length}.\n` +
      `  (expected ${stats.expected ?? 0}, unexpected ${stats.unexpected ?? 0}, ` +
      `flaky ${stats.flaky ?? 0}, skipped ${stats.skipped ?? 0})\n` +
      "  The tree and the summary come from the same run, so a disagreement means the report is\n" +
      "  truncated, doctored, or was written by a run that did not finish.",
  );
  process.exit(1);
}

if ((stats.skipped ?? 0) > 0) {
  console.error(
    `✗ the report's summary declares ${stats.skipped} skipped test(s). This suite has no\n` +
      "  intentional skips; a skip is a test that did not run, and a green job that skipped its\n" +
      "  way to zero failures is the defect this check exists to catch.",
  );
  process.exit(1);
}

// 4. Neither side was narrowed at the command line.
//
// The three checks above all compare the run against the list, which is exactly blind to a filter
// applied to BOTH: `playwright test foo.spec.ts` and `playwright test --list foo.spec.ts` agree
// perfectly on a suite of one. An audit reproduced that — narrow both files to seventy and the check
// prints "✓ 70" — and no amount of comparing can see it, because the effect is invisible by
// construction. The CAUSE is not: Playwright records the argv it was invoked with, so the run says
// whether it was told to run everything.
//
// A committed `test.only` narrows both sides the same way and leaves no argv trace, which is why
// `forbidOnly` exists in the config and why its being ON is asserted here rather than assumed.
const NARROWING = new Set([
  "--grep",
  "-g",
  "--grep-invert",
  "--shard",
  "--project",
  "-p",
  "--last-failed",
  "--only-changed",
]);

// Flags that consume the token after them. A positional argument to `playwright test` is a file
// filter, but `--workers 4` also puts a bare `4` in that position and it is not a filter — the
// control test caught exactly that, calling a legitimate run narrowed.
//
// The list is deliberately not exhaustive of Playwright's CLI, and the direction of that error is
// the point: a value-taking flag missing from here makes this check refuse a run it should have
// accepted, which is loud and gets fixed in a minute. The opposite arrangement — assuming an
// unknown flag takes a value — would swallow a real filter silently, which is the failure this
// whole file exists to prevent.
const TAKES_A_VALUE = new Set([
  "--workers",
  "-j",
  "--timeout",
  "--reporter",
  "--output",
  "--config",
  "-c",
  "--repeat-each",
  "--retries",
  "--max-failures",
  "--global-timeout",
  "--trace",
  "--pass-with-no-tests",
  ...NARROWING,
]);

function narrowedBy(argv) {
  const after = (argv ?? []).slice((argv ?? []).indexOf("test") + 1);
  return after.filter((token, at) => {
    if (token.startsWith("-")) return NARROWING.has(token.split("=")[0]);
    const before = after[at - 1] ?? "";
    // `--flag=value` consumes its own value, so only the bare `--flag value` form eats the next
    // token; a positional that follows anything else is a file filter.
    return !(before.startsWith("-") && !before.includes("=") && TAKES_A_VALUE.has(before));
  });
}

for (const [what, source] of [
  ["run", report.config],
  ["list", manifest.config],
]) {
  const narrowing = narrowedBy(source?.argv);
  if (narrowing.length > 0) {
    console.error(
      `✗ the ${what} was narrowed at the command line: ${narrowing.join(" ")}\n` +
        "  A filter applied to both the run and the list makes them agree on a subset, so every\n" +
        "  comparison above passes while most of the suite sits unexecuted. CI must invoke\n" +
        "  `playwright test` with no filter for this evidence to mean anything.",
    );
    process.exit(1);
  }
  if (source?.shard) {
    console.error(`✗ the ${what} was sharded, so it is a fraction of the suite by design.`);
    process.exit(1);
  }
}

// `forbidOnly` is what stops a committed `test.only` from narrowing both sides invisibly. It is
// configured as `!!process.env.CI`, so off locally is correct and off in CI is the hole.
if (process.env.CI && report.config?.forbidOnly !== true) {
  console.error(
    "✗ the run had `forbidOnly` off under CI. A committed `test.only` would narrow the list and\n" +
      "  the run identically, and nothing downstream could tell.",
  );
  process.exit(1);
}

console.log(
  `✓ the suite ran every test it listed: ${listed.length} listed, ${listed.length} present, ` +
    `${listed.length} executed to a real result (summary agrees: ${counted}, 0 skipped, unfiltered).`,
);

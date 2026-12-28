#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Refuses a workflow file that GitHub would reject before it runs a single job.
 *
 * ## The failure this exists for
 *
 * A mapping key with nothing under it — `env:` followed by a comment and then the next key — is
 * `null` in YAML, and GitHub rejects the file. The run fails with **no jobs at all** and one line
 * of explanation:
 *
 * ```text
 * This run likely failed because of a workflow file issue.
 * ```
 *
 * The PR shows no checks. There is no log to read, no annotation to open, and no job to bisect.
 * That can cost a full CI cycle and a diagnosis session, for three characters — the
 * whole of the mistake being deleting the last two entries under an `env:` and leaving the key.
 *
 * It is an easy mistake to make from a script, which is how it happened: a rewrite that removes
 * entries has no idea whether it emptied their parent.
 *
 * ## What it does NOT do
 *
 * This is not a YAML parser and not a workflow schema validator. The workspace has neither offline,
 * and a partial reimplementation of either would be worse than nothing — it would imply a coverage
 * it does not have. It checks one shape, the one that produces a failure with no diagnostics, and
 * says so.
 *
 * `on:`'s trigger keys are deliberately exempt: `pull_request:` with no body is valid and means
 * every pull-request event.
 *
 * ## The second check: what a fork pull request can reach (spec 035 FR-010 (c), acceptance A4)
 *
 * This repository is open source (ruling D121). On a public repository anyone can open a pull request from a
 * fork, and that pull request runs whatever the workflows say it runs. Two things must then be out
 * of its reach:
 *
 * - **Repository secrets.** GitHub withholds them from `pull_request` runs triggered by a fork, so
 *   a `secrets.*` reference under `pull_request` is safe by the platform's own rule (the job sees
 *   an empty string — `ci.yml`'s Stripe job is written for exactly that). The PRIVILEGED triggers
 *   are the danger: `pull_request_target`, `workflow_run` and `issue_comment` run in the base
 *   repository's context WITH its secrets, on events an outsider can cause. Any secret a job under
 *   one of them references is reachable from a fork unless the job refuses forks in its `if:`.
 * - **Non-GitHub-hosted runners.** A self-hosted runner runs a fork's
 *   code inside the network it sits in. Any job a fork-triggered event can start must run on a GitHub-hosted
 *   label (`ubuntu-*`, `windows-*`, `macos-*`) or refuse forks in its `if:`. A `runs-on` this
 *   check cannot resolve — an expression such as `${{ matrix.runner }}` or `${{ vars.RUNNER }}` —
 *   counts as NOT GitHub-hosted: fail closed, because "it resolves to ubuntu-latest today" is a
 *   repository-variable change away from false.
 *
 * A job refuses forks when its `if:` keeps out EVERY fork-triggerable event the workflow declares
 * — `refusesForks` below says exactly which shapes count, and an `||` never does. Same
 * not-a-parser caveat as above: it reads the shapes our workflows use, fails closed on the rest,
 * and its self-test pins each one, including the dirty fixtures A4 asks for. */
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";

/** Keys that are legitimately empty — a trigger with no filters means "all events of this kind". */
const MAY_BE_EMPTY = new Set([
  "push",
  "pull_request",
  "pull_request_target",
  "workflow_dispatch",
  "workflow_call",
  "schedule",
  "release",
  "issues",
  "issue_comment",
  "merge_group",
]);

/**
 * Every mapping key in `text` whose body is empty.
 *
 * A key is empty when the next line that is neither blank nor a comment is indented no further
 * than the key itself. Comments are skipped deliberately: `env:` followed by three comment lines
 * and then `steps:` is the exact shape that broke, and a check that stopped at the first comment
 * would have called it fine.
 */
export function emptyMappingKeys(text) {
  const lines = text.split("\n");
  const found = [];
  for (let index = 0; index < lines.length; index += 1) {
    const match = lines[index].match(/^(\s*)([A-Za-z_][A-Za-z0-9_-]*):\s*$/);
    if (!match) continue;
    const [, indent, key] = match;
    if (MAY_BE_EMPTY.has(key)) continue;
    let next = index + 1;
    while (next < lines.length && (lines[next].trim() === "" || /^\s*#/.test(lines[next]))) {
      next += 1;
    }
    const deeper = next < lines.length && lines[next].match(/^(\s*)/)[1].length > indent.length;
    if (!deeper) found.push({ line: index + 1, key, text: lines[index].trim() });
  }
  return found;
}

/** Events a fork can trigger that run WITHOUT the base repository's secrets. */
const FORK_UNPRIVILEGED = new Set([
  "pull_request",
  "pull_request_review",
  "pull_request_review_comment",
]);
/** Events an outsider can cause that run in the base repository's context, WITH its secrets. */
const FORK_PRIVILEGED = new Set(["pull_request_target", "workflow_run", "issue_comment"]);
/** GitHub-hosted runner labels: `ubuntu-latest`, `ubuntu-24.04`, `ubuntu-24.04-arm`, `windows-2025`, … */
const GITHUB_HOSTED = /^(ubuntu|windows|macos)-[A-Za-z0-9.-]+$/;
/** Every event in either set: the events a fork, or an outsider, can cause. */
const FORK_EVENTS = new Set([...FORK_UNPRIVILEGED, ...FORK_PRIVILEGED]);
/** True only for a pull request whose head is this repository — under every event. */
const SAME_REPOSITORY =
  /github\.event\.pull_request\.head\.repo\.full_name\s*==\s*github\.repository\b/;
/**
 * `!…head.repo.fork` and `…head.repo.fork == false`: true for a pull request from this repository
 * — and ALSO for an event that carries no pull request at all (`issue_comment`, `workflow_run`),
 * where the field is null and GitHub's expressions read null as false. So these refuse forks only
 * in a workflow whose fork-triggerable events are all pull-request events.
 */
const NOT_A_FORK = [
  /!\s*github\.event\.pull_request\.head\.repo\.fork\b/,
  /github\.event\.pull_request\.head\.repo\.fork\s*==\s*false\b/,
];

/**
 * Does this `if:` keep EVERY fork-triggerable event the workflow declares out of the job?
 *
 * Deliberately narrow, and it fails closed — what it cannot read as a refusal is not one:
 *
 * - An `||` anywhere is never a refusal: one side re-admits what the other refuses
 *   (`github.event_name == 'push' || github.event_name == 'pull_request'`). Nor is a negated group
 *   `!(…)`, which can invert any of the shapes below.
 * - `…head.repo.full_name == github.repository` refuses forks under any event.
 * - `!…head.repo.fork` / `… == false` refuse them only when every declared fork event is a
 *   pull-request event (see `NOT_A_FORK`).
 * - `github.event_name == '<e>'` refuses them when `<e>` is an event no fork can cause: the job runs
 *   on nothing else.
 * - `github.event_name != '<e>'` clauses (AND-ed, since `||` is out) refuse them only when together
 *   they exclude every fork-triggerable event the workflow declares — `!= 'pull_request'` in a
 *   `pull_request_target` workflow excludes nothing that matters.
 *
 * @param {string} condition the job's `if:` (empty when it has none)
 * @param {string[]} forkEvents the fork-triggerable events the workflow declares
 */
export function refusesForks(condition, forkEvents) {
  if (!condition || forkEvents.length === 0) return false;
  if (condition.includes("||") || /!\s*\(/.test(condition)) return false;
  if (SAME_REPOSITORY.test(condition)) return true;
  const pullRequestsOnly = forkEvents.every((event) => event.startsWith("pull_request"));
  if (pullRequestsOnly && NOT_A_FORK.some((pattern) => pattern.test(condition))) return true;
  for (const match of condition.matchAll(/github\.event_name\s*==\s*['"]([a-z_]+)['"]/g)) {
    if (!FORK_EVENTS.has(match[1])) return true;
  }
  const excluded = new Set(
    [...condition.matchAll(/github\.event_name\s*!=\s*['"]([a-z_]+)['"]/g)].map((m) => m[1]),
  );
  return forkEvents.every((event) => excluded.has(event));
}

function unquoteValue(value) {
  const v = value.trim();
  return (v.startsWith("'") && v.endsWith("'")) || (v.startsWith('"') && v.endsWith('"'))
    ? v.slice(1, -1)
    : v;
}

/**
 * The workflow's triggers: `on: push`, `on: [push, pull_request]`, or an `on:` block of keys.
 *
 * @param {string[]} lines
 */
export function triggers(lines) {
  const found = new Set();
  const index = lines.findIndex((line) => /^(on|"on"|'on'|true):/.test(line));
  if (index === -1) return found;
  const inline = lines[index]
    .replace(/^[^:]+:\s*/, "")
    .replace(/#.*$/, "")
    .trim();
  if (inline) {
    for (const name of inline.replace(/^\[|\]$/g, "").split(",")) {
      if (unquoteValue(name)) found.add(unquoteValue(name));
    }
    return found;
  }
  for (let i = index + 1; i < lines.length; i += 1) {
    const line = lines[i];
    if (line.trim() === "" || /^\s*#/.test(line)) continue;
    if (!/^\s/.test(line)) break;
    const key = line.match(/^ {2}([A-Za-z_]+):/) ?? line.match(/^ {2}- ([A-Za-z_]+)\s*$/);
    if (key) found.add(key[1]);
  }
  return found;
}

/**
 * The jobs of a workflow, each with its runner labels, its `if:`, and the secrets it names.
 *
 * @param {string[]} lines
 * @returns {{ name: string, line: number, runsOn: string[], condition: string, secrets: string[] }[]}
 */
export function jobs(lines) {
  const start = lines.findIndex((line) => /^jobs:\s*$/.test(line));
  if (start === -1) return [];
  const out = [];
  let current = null;
  let inRunsOn = false;
  for (let i = start + 1; i < lines.length; i += 1) {
    const line = lines[i];
    if (line.trim() === "" || /^\s*#/.test(line)) continue;
    if (!/^\s/.test(line)) break;
    const job = line.match(/^ {2}([A-Za-z0-9_-]+):\s*$/);
    if (job) {
      current = { name: job[1], line: i + 1, runsOn: [], condition: "", secrets: [] };
      out.push(current);
      inRunsOn = false;
      continue;
    }
    if (!current) continue;
    const runsOn = line.match(/^ {4}runs-on:\s*(.*)$/);
    if (runsOn) {
      const value = runsOn[1].replace(/\s+#.*$/, "").trim();
      inRunsOn = value === "";
      if (value) {
        const list = value.startsWith("[") ? value.replace(/^\[|\]$/g, "").split(",") : [value];
        current.runsOn.push(...list.map(unquoteValue).filter(Boolean));
      }
    } else if (/^ {4}\S/.test(line)) {
      inRunsOn = false;
    } else if (inRunsOn) {
      const label = line.match(/^\s+-\s+(.+)$/) ?? line.match(/^\s+(?:labels|group):\s*(.+)$/);
      if (label) current.runsOn.push(unquoteValue(label[1].replace(/\s+#.*$/, "")));
    }
    const condition = line.match(/^ {4}if:\s*(.+)$/);
    if (condition) current.condition = condition[1];
    for (const match of line.matchAll(/secrets\.([A-Za-z_][A-Za-z0-9_]*)/g)) {
      if (match[1] !== "GITHUB_TOKEN") current.secrets.push(match[1]);
    }
    if (/^\s+secrets:\s*inherit\b/.test(line)) current.secrets.push("(inherit — every secret)");
  }
  return out;
}

/**
 * What a fork pull request could reach in this workflow. Returns the offences (each a sentence)
 * and the notes worth printing — secrets referenced under `pull_request`, which GitHub withholds.
 *
 * @param {string} text the workflow file
 */
export function forkExposure(text) {
  const lines = text.split("\n").map((line) => line.replace(/\r$/, ""));
  const on = triggers(lines);
  const privileged = [...on].filter((name) => FORK_PRIVILEGED.has(name));
  const unprivileged = [...on].filter((name) => FORK_UNPRIVILEGED.has(name));
  const offences = [];
  const notes = [];
  if (privileged.length === 0 && unprivileged.length === 0)
    return { offences, notes, forkable: false };

  // Secrets named outside any job (a workflow-level `env:`) reach every job.
  const jobsStart = lines.findIndex((line) => /^jobs:\s*$/.test(line));
  const header = jobsStart === -1 ? lines : lines.slice(0, jobsStart);
  const workflowSecrets = [];
  for (const line of header) {
    for (const match of line.matchAll(/secrets\.([A-Za-z_][A-Za-z0-9_]*)/g)) {
      if (match[1] !== "GITHUB_TOKEN") workflowSecrets.push(match[1]);
    }
  }

  for (const job of jobs(lines)) {
    if (refusesForks(job.condition, [...privileged, ...unprivileged])) continue;
    const hosted = job.runsOn.length > 0 && job.runsOn.every((label) => GITHUB_HOSTED.test(label));
    const secrets = [...new Set([...workflowSecrets, ...job.secrets])];
    const events = [...privileged, ...unprivileged].join(", ");
    if (!hosted) {
      offences.push(
        `job \`${job.name}\` (line ${job.line}) runs on \`${job.runsOn.join(", ") || "(no runs-on)"}\` ` +
          `under ${events} — a fork's code would run on a runner that is not provably GitHub-hosted. ` +
          "Use a GitHub-hosted label, or refuse forks in the job's `if:`.",
      );
    }
    if (privileged.length > 0 && secrets.length > 0) {
      offences.push(
        `job \`${job.name}\` (line ${job.line}) names ${secrets.join(", ")} under ${privileged.join(", ")}, ` +
          "which runs with the base repository's secrets on events an outsider can cause. Refuse " +
          "forks in the job's `if:`, or move the job to an unprivileged trigger.",
      );
    } else if (secrets.length > 0) {
      notes.push(
        `job \`${job.name}\` names ${secrets.join(", ")} under ${unprivileged.join(", ")} — GitHub ` +
          "withholds secrets from fork pull requests, so a fork sees them empty (keep the private-repo " +
          "setting that sends secrets to fork PRs off)",
      );
    }
  }
  return { offences, notes, forkable: true };
}
/** The cases this check must get right, including the ones it must NOT report. */
function selfTest() {
  const cases = [
    [
      "the shape that broke: a key emptied by a rewrite, with its comment left behind",
      "jobs:\n  a:\n    env:\n    # a comment the removal left behind\n    steps:\n      - run: true\n",
      1,
    ],
    [
      "the same, with no comment between",
      "jobs:\n  a:\n    env:\n    steps:\n      - run: true\n",
      1,
    ],
    ["a key emptied at the very end of the file", "jobs:\n  a:\n    env:\n", 1],
    ["a populated key is fine", "jobs:\n  a:\n    env:\n      FOO: bar\n", 0],
    [
      "a populated key whose first line is a comment is fine",
      "jobs:\n  a:\n    env:\n      # why\n      FOO: bar\n",
      0,
    ],
    [
      "an `on:` trigger with no filters is valid and must not be reported",
      "on:\n  pull_request:\n  push:\n    branches: [main]\n",
      0,
    ],
    [
      "a sequence under the key counts as a body",
      "jobs:\n  a:\n    steps:\n      - run: true\n",
      0,
    ],
    [
      "a block scalar is a value, not an empty key",
      "jobs:\n  a:\n    steps:\n      - run: |\n          echo hi\n",
      0,
    ],
    ["a key with an inline value is never empty", "jobs:\n  a:\n    runs-on: ubuntu-latest\n", 0],
    [
      "two empties are both reported",
      "jobs:\n  a:\n    env:\n    steps:\n      - run: true\n  b:\n    env:\n    steps:\n      - run: true\n",
      2,
    ],
  ];
  let failures = 0;
  for (const [name, text, expected] of cases) {
    const got = emptyMappingKeys(text).length;
    if (got !== expected) {
      console.error(`  self-test FAILED: ${name} — expected ${expected}, got ${got}`);
      failures += 1;
    }
  }
  if (failures > 0) {
    console.error(`workflow-shape self-test: ${failures} of ${cases.length} cases failed`);
    process.exit(1);
  }
  return cases.length;
}

/** The fork-exposure cases, including the dirty fixtures spec 035 A4 asks for. */
function forkSelfTest() {
  const job = (body) => `jobs:\n  a:\n${body}\n    steps:\n      - run: true\n`;
  // A GitHub Actions expression, built rather than written, so no plain string holds `${{`.
  const gh = (inner) => `\${{ ${inner} }}`;
  const cases = [
    [
      "DIRTY: pull_request_target naming a repository secret",
      `on:\n  pull_request_target:\n${job(`    runs-on: ubuntu-latest\n    env:\n      KEY: ${gh("secrets.DEPLOY_KEY")}`)}`,
      1,
    ],
    [
      "DIRTY: a fork pull request on a self-hosted runner",
      `on:\n  pull_request:\n${job("    runs-on: [self-hosted, linux]")}`,
      1,
    ],
    [
      "DIRTY: a runner from a repository variable is not provably GitHub-hosted",
      `on: [push, pull_request]\n${job(`    runs-on: ${gh("vars.RUNNER_LINUX_X64_8 || 'ubuntu-latest'")}`)}`,
      1,
    ],
    [
      "DIRTY: workflow_run with a workflow-level secret",
      `on:\n  workflow_run:\n    workflows: [CI]\nenv:\n  T: ${gh("secrets.NPM_TOKEN")}\n${job("    runs-on: ubuntu-latest")}`,
      1,
    ],
    [
      "DIRTY: a block-list runs-on naming a self-hosted label",
      `on:\n  pull_request:\n${job("    runs-on:\n      - self-hosted\n      - arc")}`,
      1,
    ],
    [
      "DIRTY (review 2026-10-25): `!= 'pull_request'` does not keep pull_request_target out",
      `on:\n  pull_request_target:\n${job(`    if: github.event_name != 'pull_request'\n    runs-on: ubuntu-latest\n    env:\n      KEY: ${gh("secrets.DEPLOY_KEY")}`)}`,
      1,
    ],
    [
      "DIRTY (review 2026-10-25): an `||` re-admits pull_request onto a self-hosted runner",
      `on: [push, pull_request]\n${job("    if: github.event_name == 'push' || github.event_name == 'pull_request'\n    runs-on: [self-hosted]")}`,
      1,
    ],
    [
      "DIRTY: `!…head.repo.fork` is true on issue_comment, which carries no pull request",
      `on:\n  issue_comment:\n${job(`    if: ${"!"}github.event.pull_request.head.repo.fork\n    runs-on: ubuntu-latest\n    env:\n      KEY: ${gh("secrets.DEPLOY_KEY")}`)}`,
      1,
    ],
    [
      "DIRTY: a negated group can invert a refusal",
      `on:\n  pull_request:\n${job("    if: !(github.event.pull_request.head.repo.full_name == github.repository)\n    runs-on: [self-hosted]")}`,
      1,
    ],
    [
      "clean: `!= 'pull_request'` excludes every fork event a push + pull_request workflow declares",
      `on: [push, pull_request]\n${job("    if: github.event_name != 'pull_request'\n    runs-on: [self-hosted]")}`,
      0,
    ],
    [
      "clean: `== 'push'` on a self-hosted runner",
      `on: [push, pull_request]\n${job("    if: github.event_name == 'push' && github.ref == 'refs/heads/develop'\n    runs-on: [self-hosted]")}`,
      0,
    ],
    [
      "clean: ci.yml's shape — pull_request on ubuntu-latest, secrets withheld from forks",
      `on:\n  push:\n    branches: [main]\n  pull_request:\n${job(`    runs-on: ubuntu-latest\n    env:\n      S: ${gh("secrets.STRIPE_SECRET_TEST_KEY")}`)}`,
      0,
    ],
    [
      "clean: push-only on a self-hosted runner (k8s-build's shape)",
      `on:\n  push:\n    branches: [develop]\n  workflow_dispatch:\n${job(`    runs-on: ${gh("matrix.runner")}`)}`,
      0,
    ],
    [
      "clean: a self-hosted job that refuses forks in its if:",
      `on:\n  pull_request:\n${job("    if: github.event.pull_request.head.repo.full_name == github.repository\n    runs-on: [self-hosted]")}`,
      0,
    ],
    [
      "clean: pull_request_target that only labels, with GITHUB_TOKEN alone",
      `on: pull_request_target\n${job(`    runs-on: ubuntu-24.04\n    env:\n      GH: ${gh("secrets.GITHUB_TOKEN")}`)}`,
      0,
    ],
  ];
  let failures = 0;
  for (const [name, text, expected] of cases) {
    const got = forkExposure(text).offences.length;
    if (got !== expected) {
      console.error(`  self-test FAILED: ${name} — expected ${expected}, got ${got}`);
      failures += 1;
    }
  }
  if (failures > 0) {
    console.error(`workflow-shape fork self-test: ${failures} of ${cases.length} cases failed`);
    process.exit(1);
  }
  return cases.length;
}

const cases = selfTest();
const forkCases = forkSelfTest();
if (process.argv.includes("--self-test")) {
  console.log(
    `workflow shape self-test ok: ${cases} empty-key cases and ${forkCases} fork-exposure cases ` +
      "(nine dirty fixtures fail: pull_request_target with a secret — also behind `!= 'pull_request'`, " +
      "a fork PR on a self-hosted or variable runner — also behind an `||` or a negated group, " +
      "workflow_run with a workflow-level secret, issue_comment behind `!…fork`)",
  );
  process.exit(0);
}
const dir = ".github/workflows";
let files;
try {
  files = readdirSync(dir).filter((name) => name.endsWith(".yml") || name.endsWith(".yaml"));
} catch {
  console.log("workflow shape: no .github/workflows directory — nothing to check");
  process.exit(0);
}

let offences = 0;
let exposures = 0;
let forkable = 0;
for (const name of files) {
  const path = join(dir, name);
  const text = readFileSync(path, "utf8");
  for (const hit of emptyMappingKeys(text)) {
    console.error(
      `${path}:${hit.line}  \`${hit.text}\` has nothing under it. GitHub reads an empty mapping ` +
        "as null and refuses the file — the run then fails with NO jobs and no diagnostics. " +
        "Give it a body or remove the key.",
    );
    offences += 1;
  }
  const exposure = forkExposure(text);
  if (exposure.forkable) forkable += 1;
  for (const offence of exposure.offences) {
    console.error(`${path}: ${offence}`);
    exposures += 1;
  }
  for (const note of exposure.notes) console.log(`  note — ${path}: ${note}`);
}

if (offences > 0 || exposures > 0) {
  if (offences > 0) {
    console.error(
      `\nworkflow shape: ${offences} empty mapping key(s). Each one stops every job in that file ` +
        "from running at all.",
    );
  }
  if (exposures > 0) {
    console.error(
      `\nworkflow shape: ${exposures} job(s) a fork pull request could use to reach a repository ` +
        "secret or a non-GitHub-hosted runner (spec 035 FR-010 (c)). Gate the job; do not delete it.",
    );
  }
  process.exit(1);
}
console.log(
  `workflow shape ok: ${files.length} workflow file(s), no empty mapping keys; ${forkable} reachable ` +
    "from a fork pull request, and none of those reaches a repository secret or a non-GitHub-hosted " +
    `runner (self-test: ${cases} empty-key cases, ${forkCases} fork-exposure cases)`,
);

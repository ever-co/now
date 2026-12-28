#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Refuses a test-id generator that ADDS its counter to the clock.
 *
 * ## The failure this exists for
 *
 * Test fixtures build unique names from `SystemTime::now()`. Tests in one binary run concurrently,
 * so two calls read the same tick, two ids a test believed were distinct are one id, and the second
 * insert conflicts on a key the product never reused — which surfaces as a **product** assertion
 * failing ("the test's own key must be fresh"), never as "duplicate id".
 *
 * The answer is a process-wide atomic counter — but not one ADDED to the nanoseconds:
 *
 * ```rust
 * let nanos = now_nanos() + u128::from(NEXT.fetch_add(1, Ordering::Relaxed));
 * format!("{label}{nanos}")
 * ```
 *
 * A sum is one number two different pairs can reach: tick `T` with counter 5 and tick `T+2` with
 * counter 3 both render `T+5`. A concurrency test meets it only by chance — 2 duplicates in 2000
 * — so the shape can pass review WITH a test written to prove it cannot happen.
 *
 * The counter must be a SEPARATE FIELD. It is injective on its own; the clock only keeps ids fresh
 * across runs.
 *
 * ## What it does NOT do
 *
 * It does not parse Rust and it does not verify that a generator is unique — it refuses one exact
 * shape, the one this failure takes in practice. A generator that reaches the same defect by
 * another route is out of scope, and saying so is better than implying a coverage this has not got.
 */
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

/** The offence: a counter folded into the clock's value rather than rendered beside it. */
const ADDS_THE_COUNTER = /\+\s*u128::from\(\s*[A-Z_]+\.fetch_add\(/;

/**
 * Every `.rs` file under `roots`, depth-first.
 *
 * `target/` is skipped explicitly rather than by an ignore file: it holds generated copies of the
 * sources, and a guard that reported the same offence twice — once in a path nobody can edit —
 * teaches the reader to distrust it.
 */
function rustFiles(dir, out = []) {
  let entries;
  try {
    entries = readdirSync(dir);
  } catch {
    return out;
  }
  for (const name of entries) {
    if (name === "target" || name === "node_modules" || name === ".git") continue;
    const path = join(dir, name);
    if (statSync(path).isDirectory()) rustFiles(path, out);
    else if (name.endsWith(".rs")) out.push(path);
  }
  return out;
}

/** The lines in `text` that fold a counter into a clock value. */
export function addedCounters(text) {
  return text
    .split("\n")
    .map((line, index) => ({ line: index + 1, text: line.trim() }))
    .filter((row) => ADDS_THE_COUNTER.test(row.text));
}

/** The cases this check must get right, including the ones it must NOT report. */
function selfTest() {
  const cases = [
    [
      "the shape that shipped twice",
      "    let nanos = now()\n        + u128::from(NEXT.fetch_add(1, Ordering::Relaxed));\n",
      1,
    ],
    [
      "the same, fully qualified",
      "        + u128::from(SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed));\n",
      1,
    ],
    [
      "the correct shape is not reported",
      '    let nanos = now();\n    let seq = NEXT.fetch_add(1, Ordering::Relaxed);\n    format!("{label}{nanos}-{seq}")\n',
      0,
    ],
    [
      "a counter used for anything else is not reported",
      "    let ordinal = COUNTER.fetch_add(1, Ordering::Relaxed);\n    assert_eq!(calls.fetch_add(1, Ordering::SeqCst), 0);\n",
      0,
    ],
    ["a plain addition with no counter is not reported", "    let nanos = now() + 1;\n", 0],
  ];
  let failures = 0;
  for (const [name, text, expected] of cases) {
    const got = addedCounters(text).length;
    if (got !== expected) {
      console.error(`  self-test FAILED: ${name} — expected ${expected}, got ${got}`);
      failures += 1;
    }
  }
  if (failures > 0) {
    console.error(`test-id shape self-test: ${failures} of ${cases.length} cases failed`);
    process.exit(1);
  }
  return cases.length;
}

const cases = selfTest();
const files = [...rustFiles("crates"), ...rustFiles("apps")];
let offences = 0;
for (const path of files) {
  for (const hit of addedCounters(readFileSync(path, "utf8"))) {
    console.error(
      `${path}:${hit.line}  a counter is being ADDED to a clock value. Two different ` +
        "(tick, counter) pairs reach the same sum, so the ids are not unique — render the " +
        'counter as its own field instead: `format!("{label}{nanos}-{seq}")`.',
    );
    offences += 1;
  }
}

if (offences > 0) {
  console.error(
    `\ntest id shape: ${offences} generator(s) fold a counter into a clock. This has shipped ` +
      "twice and presents as an idempotency failure in an unrelated product assertion.",
  );
  process.exit(1);
}
console.log(
  `test id shape ok: ${files.length} Rust file(s), no counter folded into a clock ` +
    `(self-test: ${cases} cases, including the three that must NOT be reported)`,
);

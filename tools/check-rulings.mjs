#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Every ruling id the repository cites has an entry in `docs/decisions/rulings.md`.
 *
 * Code comments, tests, specs and docs cite rulings by id (`D26`, `D74 §2.22`). A citation is only
 * useful when a reader can look it up, so the register holds one entry per cited id, marked by an
 * anchor (`<a id="d74"></a>`). This check reads every tracked text file, collects each `D<n>` it
 * cites, and fails with one `file:line` per id that has no entry.
 *
 * Run from the repo root:
 *
 *     node tools/check-rulings.mjs              # the real check
 *     node tools/check-rulings.mjs --self-test  # prove the checker can fail
 *
 * The self-test plants a citation of an id the register does not have and requires the scan to
 * report it, then requires a file citing only registered ids to come back clean. A scanner that
 * reads nothing passes forever, which is what the control is for.
 */
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const REGISTER = "docs/decisions/rulings.md";

/** Not read: the register itself, lockfiles, and files that are not text. */
const SKIP =
  /(^|\/)(pnpm-lock\.yaml|Cargo\.lock)$|\.(lock|png|jpe?g|gif|ico|webp|avif|svg|ttf|otf|woff2?|pdf|zip|gz)$/i;

/**
 * Ids that look like citations and are not. `D999` is the deliberately unknown ruling in spec
 * 021's invalid-evidence fixtures: the validator must refuse it, so it must not have an entry.
 */
const NOT_CITATIONS = new Set([999]);

const CITATION = /(?<![\w-])D0*([1-9]\d{0,2})\b/g;

/** The ids the register has an entry for. */
export function registered(text) {
  return new Set([...text.matchAll(/<a id="d(\d+)"><\/a>/g)].map((m) => Number(m[1])));
}

/** `[id, "file:line"]` for every citation in `text` of an id `known` does not hold. */
export function unregistered(file, text, known) {
  const out = [];
  text.split("\n").forEach((line, index) => {
    for (const match of line.matchAll(CITATION)) {
      const id = Number(match[1]);
      if (!known.has(id) && !NOT_CITATIONS.has(id)) out.push([id, `${file}:${index + 1}`]);
    }
  });
  return out;
}

function tracked() {
  return execFileSync("git", ["ls-files", "-z"], {
    cwd: ROOT,
    encoding: "utf8",
    maxBuffer: 1 << 26,
  })
    .split("\0")
    .filter((file) => file && file !== REGISTER && !SKIP.test(file));
}

function read(file) {
  try {
    const text = readFileSync(join(ROOT, file), "utf8");
    return text.includes("\0") ? null : text;
  } catch {
    // A file deleted in the working tree but still in the index.
    return null;
  }
}

/** One line per missing id, with the first place that cites it, in id order. */
function report(found) {
  const first = new Map();
  const count = new Map();
  for (const [id, where] of found) {
    if (!first.has(id)) first.set(id, where);
    count.set(id, (count.get(id) ?? 0) + 1);
  }
  return [...first.keys()]
    .sort((a, b) => a - b)
    .map((id) => `  D${id}: ${count.get(id)} citation(s), first at ${first.get(id)}`);
}

function selfTest(known) {
  const missing = Math.max(...known) + 1;
  const planted = unregistered("planted.md", `See D${missing} §2 and D1.\n`, known);
  if (planted.length !== 1 || planted[0][0] !== missing) {
    console.error(`✗ self-test: a citation of D${missing}, which has no entry, was not reported`);
    process.exit(1);
  }
  const clean = unregistered(
    "control.md",
    `D1, D01 and \`D${Math.min(...known)} §3\`; D999 is a fixture.\n`,
    known,
  );
  if (clean.length !== 0) {
    console.error(`✗ self-test: registered ids were reported: ${JSON.stringify(clean)}`);
    process.exit(1);
  }
  if (registered('<a id="d7"></a>\n## D7').size !== 1) {
    console.error("✗ self-test: the register's anchors are not read");
    process.exit(1);
  }
  console.log(
    "✓ check-rulings self-test: an unregistered citation is reported, registered ones are not",
  );
}

const known = registered(readFileSync(join(ROOT, REGISTER), "utf8"));
if (known.size === 0) {
  console.error(`✗ ${REGISTER} has no entries: the anchors are not where this check reads them`);
  process.exit(1);
}

if (process.argv.includes("--self-test")) {
  selfTest(known);
} else {
  const files = tracked();
  const found = files.flatMap((file) => {
    const text = read(file);
    return text === null ? [] : unregistered(file, text, known);
  });
  if (found.length > 0) {
    console.error(`✗ ruling ids cited with no entry in ${REGISTER}:`);
    console.error(report(found).join("\n"));
    process.exit(1);
  }
  console.log(
    `✓ every ruling id cited in ${files.length} files has an entry in ${REGISTER} (${known.size} entries)`,
  );
}

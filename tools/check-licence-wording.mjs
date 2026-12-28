#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Do the files that state this repository's licence still say Apache-2.0 — and nothing that
 * contradicts it?
 *
 * ## Why this exists
 *
 * Ever Now's own code is Apache-2.0 (ruling D121), and eleven places state it: `LICENSE`,
 * `AGENTS.md` §1, constitution II, the README, `SECURITY.md`, `deny.toml`, three architecture docs,
 * `Cargo.toml` and the workspace crates through it (spec 035 FR-008). One "proprietary and
 * confidential" left in any of them is the sentence a reader, or a lawyer, quotes, and such wording
 * comes back the cheap way — a paragraph restored from an old branch, a doc regenerated from an old
 * template — so the absence needs a gate, not a memory (spec 035 acceptance A3).
 *
 * ## What it checks
 *
 * 1. **Wording (A3).** None of `WORDING_FILES` calls our code "proprietary", "closed source",
 *    `LicenseRef-Proprietary` or "all rights reserved" — except the lines in `HISTORY_QUOTES`,
 *    each named by file and text with its reason. A listed line that no longer appears fails: a
 *    stale allowance is how a list like this quietly becomes a licence to say anything.
 * 2. **`LICENSE` is the unmodified Apache License 2.0** — its SHA-256 is the apache.org file's
 *    (FR-001). A licence edited "slightly" is a different licence.
 * 3. **`NOTICE` carries the copyright line and the trademark sentence** (FR-001, OP-035-1).
 * 4. **Every `package.json` says `"license": "Apache-2.0"` and keeps `"private": true`** (FR-003),
 *    and `Cargo.toml`'s `[workspace.package]` says `license = "Apache-2.0"` and the right repository
 *    with `publish = false` (FR-002). `cargo deny` checks that each crate inherits it.
 *
 * It does not read rendered site copy: the footer's "© 2026 Ever Co. LTD All rights reserved." is
 * the hosted service's statement about its own pages, and making brand and legal strings
 * configurable is spec 035 Part B. Nor does it read `specs/`: dated contract documents there record
 * the licence metadata of their time.
 *
 * Run with `--self-test` to prove it can fail: a fixture line calling the code proprietary fails.
 */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** FR-008's files, plus the other places the repository states its own licence. */
export const WORDING_FILES = [
  "AGENTS.md",
  "CLAUDE.md",
  "README.md",
  "SECURITY.md",
  "CONTRIBUTING.md",
  "TRADEMARKS.md",
  "NOTICE",
  "LICENSE",
  "deny.toml",
  "Cargo.toml",
  ".specify/memory/constitution.md",
  "docs/architecture/README.md",
  "docs/architecture/overview.md",
  "docs/architecture/stack-and-licensing.md",
  "docs/architecture/monorepo-guide.md",
];

/** Wording that contradicts the licence, in the shapes it takes. */
export const FORBIDDEN = [
  { pattern: /\bproprietary\b/i, what: '"proprietary"' },
  { pattern: /\bclosed[\s-]+source\b/i, what: '"closed source"' },
  { pattern: /LicenseRef-Proprietary/, what: "`LicenseRef-Proprietary`" },
  { pattern: /\ball rights reserved\b/i, what: '"all rights reserved"' },
];

/**
 * Lines that may use one of the phrases above, each named by its file, a fragment of the line, and
 * why.
 */
export const HISTORY_QUOTES = [
  {
    file: "README.md",
    text: "#### Copyright © 2026-present, Ever Co. LTD. All rights reserved",
    reason:
      "the README's standard Ever copyright line, for the Ever marks and the project's own text; the code's licence is the README's License section and LICENSE",
  },
];

/** SHA-256 of https://www.apache.org/licenses/LICENSE-2.0.txt (11,358 bytes). */
export const APACHE_2_0_SHA256 = "cfc7749b96f63bd31c3c42b5c471bf756814053e847c10f3eb003417bc523d30";

/**
 * True when `bytes` are the apache.org file, or that file without its first byte when that byte is
 * the empty first line, which this repository's copy omits; the licence text itself is unchanged,
 * and any other edit still fails.
 */
export function isApacheLicence(bytes) {
  if (bytes === null) return false;
  if (sha256(bytes) === APACHE_2_0_SHA256) return true;
  return (
    bytes[0] !== 0x0a && sha256(Buffer.concat([Buffer.from("\n"), bytes])) === APACHE_2_0_SHA256
  );
}

export const NOTICE_LINES = [
  "Copyright 2026 Ever Co. LTD and contributors",
  "The Apache License, Version 2.0 grants no permission to use them",
];

const RED = "\x1b[31m";
const GREEN = "\x1b[32m";
const OFF = "\x1b[0m";

/**
 * The forbidden-wording offences in one file's text.
 *
 * @param {string} file
 * @param {string} text
 * @param {typeof HISTORY_QUOTES} quotes
 * @returns {{ offences: { file: string, line: number, what: string, text: string }[], used: Set<number> }}
 */
export function wordingOffences(file, text, quotes = HISTORY_QUOTES) {
  const offences = [];
  const used = new Set();
  const lines = text.split("\n");
  lines.forEach((line, index) => {
    for (const { pattern, what } of FORBIDDEN) {
      if (!pattern.test(line)) continue;
      const allowed = quotes.findIndex((q) => q.file === file && line.includes(q.text));
      if (allowed !== -1) {
        used.add(allowed);
        continue;
      }
      offences.push({ file, line: index + 1, what, text: line.trim().slice(0, 160) });
    }
  });
  return { offences, used };
}

/** The manifest offences: package.json and the workspace Cargo.toml. */
export function manifestOffences(packageJsons, cargoToml) {
  const offences = [];
  for (const [file, text] of packageJsons) {
    let pkg;
    try {
      pkg = JSON.parse(text);
    } catch {
      offences.push(`${file}: not valid JSON`);
      continue;
    }
    if (pkg.license !== "Apache-2.0") {
      offences.push(
        `${file}: "license" is ${JSON.stringify(pkg.license)}, not "Apache-2.0" (FR-003)`,
      );
    }
    if (pkg.private !== true) {
      offences.push(
        `${file}: "private" must stay true — nothing is published to a registry (FR-003)`,
      );
    }
  }
  const section = cargoToml.match(/\[workspace\.package\]([\s\S]*?)(?:\n\[|$)/);
  const body = section ? section[1] : "";
  if (!/^license\s*=\s*"Apache-2\.0"\s*$/m.test(body)) {
    offences.push('Cargo.toml: [workspace.package] license is not "Apache-2.0" (FR-002)');
  }
  if (!/^repository\s*=\s*"https:\/\/github\.com\/ever-co\/now"\s*$/m.test(body)) {
    offences.push(
      'Cargo.toml: [workspace.package] repository is not "https://github.com/ever-co/now" (FR-002)',
    );
  }
  if (!/^publish\s*=\s*false\s*$/m.test(body)) {
    offences.push("Cargo.toml: [workspace.package] publish = false must stay (FR-002)");
  }
  return offences;
}

function sha256(text) {
  return createHash("sha256").update(text).digest("hex");
}

/** The cases this check must get right. */
function selfTest() {
  const results = [];
  const check = (name, ok) => results.push([name, ok]);
  const quotes = [{ file: "a.md", text: "was closed source until D121", reason: "history" }];

  check(
    "DIRTY CONTROL (A3): a line reintroducing the old wording fails",
    wordingOffences("README.md", "# Ever Now\n\n> 🔒 **Proprietary and confidential.**\n", quotes)
      .offences.length === 1,
  );
  check(
    '"closed-source" with a hyphen fails',
    wordingOffences("SECURITY.md", "This is a closed-source repository.\n", quotes).offences
      .length === 1,
  );
  check(
    "the old Cargo identifier fails",
    wordingOffences("docs/x.md", 'license = "LicenseRef-Proprietary"\n', quotes).offences.length >=
      1,
  );
  check(
    "clean wording passes",
    wordingOffences("README.md", "Licence: Apache-2.0.\n", quotes).offences.length === 0,
  );
  const history = wordingOffences("a.md", "It was closed source until D121.\n", quotes);
  check(
    "a listed history quote passes, and is marked used",
    history.offences.length === 0 && history.used.has(0),
  );
  check(
    "the same words in ANOTHER file are not covered by that quote",
    wordingOffences("b.md", "It was closed source until D121.\n", quotes).offences.length === 1,
  );

  const goodPkg = JSON.stringify({ name: "x", private: true, license: "Apache-2.0" });
  const cargo =
    '[workspace.package]\nlicense = "Apache-2.0"\nrepository = "https://github.com/ever-co/now"\npublish = false\n\n[workspace.lints]\n';
  check("good manifests pass", manifestOffences([["p.json", goodPkg]], cargo).length === 0);
  check(
    "a package.json without the licence fails",
    manifestOffences([["p.json", JSON.stringify({ name: "x", private: true })]], cargo).length ===
      1,
  );
  check(
    "a package.json that drops private fails",
    manifestOffences([["p.json", JSON.stringify({ name: "x", license: "Apache-2.0" })]], cargo)
      .length === 1,
  );
  check(
    "the old Cargo licence and repository fail",
    manifestOffences(
      [],
      cargo
        .replace('"Apache-2.0"', '"LicenseRef-Proprietary"')
        .replace("ever-co/now", "attacker/foreign"),
    ).length === 2,
  );
  // The pin itself, against the real bytes: the committed LICENSE hashes to it, and the same bytes
  // with one character changed do not — so neither a wrong constant nor an edited licence passes.
  const licenceBytes = existsSync(join(ROOT, "LICENSE"))
    ? readFileSync(join(ROOT, "LICENSE"))
    : null;
  check(
    "the committed LICENSE is the pinned apache.org text (its leading empty line optional)",
    isApacheLicence(licenceBytes),
  );
  check(
    "CONTROL: the same LICENSE with one byte changed is not",
    licenceBytes !== null &&
      !isApacheLicence(Buffer.concat([licenceBytes.subarray(0, -1), Buffer.from("x")])),
  );
  check(
    "CONTROL: the same LICENSE with two leading empty lines is not",
    licenceBytes !== null && !isApacheLicence(Buffer.concat([Buffer.from("\n\n"), licenceBytes])),
  );

  const failures = results.filter(([, ok]) => !ok);
  for (const [name] of failures) console.error(`  ${RED}self-test FAILED${OFF}: ${name}`);
  if (failures.length > 0) {
    console.error(
      `${RED}licence-wording self-test: ${failures.length} of ${results.length} cases failed${OFF}`,
    );
    process.exit(1);
  }
  return results.length;
}

function main() {
  const total = selfTest();
  if (process.argv.includes("--self-test")) {
    console.log(
      `${GREEN}licence-wording self-test ok${OFF}: ${total} cases — a line reintroducing "proprietary" or ` +
        '"closed source" fails, a listed history quote passes only in its own file, and a package.json ' +
        "or Cargo.toml that loses its licence fails",
    );
    return;
  }

  const problems = [];
  const usedQuotes = new Set();
  let opened = 0;
  for (const file of WORDING_FILES) {
    const full = join(ROOT, file);
    if (!existsSync(full)) {
      problems.push(
        `${file}: missing — it is one of the files that states this repository's licence`,
      );
      continue;
    }
    opened += 1;
    const { offences, used } = wordingOffences(file, readFileSync(full, "utf8"));
    for (const index of used) usedQuotes.add(index);
    for (const o of offences) {
      problems.push(
        `${o.file}:${o.line}  says ${o.what} — our code is Apache-2.0 (D121):  ${o.text}`,
      );
    }
  }
  HISTORY_QUOTES.forEach((quote, index) => {
    if (!usedQuotes.has(index)) {
      problems.push(
        `${quote.file}: the history quote "${quote.text.slice(0, 60)}…" is listed but no longer appears — remove the entry`,
      );
    }
  });

  const licence = existsSync(join(ROOT, "LICENSE"))
    ? readFileSync(join(ROOT, "LICENSE"))
    : Buffer.alloc(0);
  if (!isApacheLicence(licence)) {
    problems.push(
      "LICENSE: not the unmodified Apache License 2.0 text (its SHA-256 differs from the apache.org " +
        "file) — FR-001 requires it verbatim",
    );
  }
  // Whitespace-normalised: NOTICE is wrapped at 78 columns, and a re-wrap is not a change.
  const notice = existsSync(join(ROOT, "NOTICE"))
    ? readFileSync(join(ROOT, "NOTICE"), "utf8").replace(/\s+/g, " ")
    : "";
  for (const line of NOTICE_LINES) {
    if (!notice.includes(line)) problems.push(`NOTICE: missing ${JSON.stringify(line)} (FR-001)`);
  }

  const packageFiles = execFileSync(
    "git",
    [
      "ls-files",
      "--cached",
      "--others",
      "--exclude-standard",
      "-z",
      "--",
      "package.json",
      "*/package.json",
    ],
    {
      cwd: ROOT,
      encoding: "utf8",
    },
  )
    .split("\0")
    .filter(
      (f) =>
        f && !f.includes("node_modules/") && !f.startsWith("specs/") && !f.startsWith("tests/"),
    );
  const manifests = packageFiles.map((f) => [f, readFileSync(join(ROOT, f), "utf8")]);
  if (manifests.length === 0)
    problems.push("no package.json found — a scan of nothing is not a pass");
  problems.push(...manifestOffences(manifests, readFileSync(join(ROOT, "Cargo.toml"), "utf8")));

  if (problems.length > 0) {
    for (const problem of problems) console.error(`${RED}✗${OFF} ${problem}`);
    console.error(
      `\n${RED}licence wording: ${problems.length} problem(s)${OFF} (spec 035 FR-001/002/003/008, A3)`,
    );
    process.exit(1);
  }
  console.log(
    `${GREEN}licence wording ok${OFF}: ${opened} files say Apache-2.0 and nothing contradicting it ` +
      `(${HISTORY_QUOTES.length} listed line(s) allowed); LICENSE is the apache.org text; ` +
      `NOTICE carries the copyright and trademark lines; ${manifests.length} package.json and the ` +
      `workspace Cargo.toml say Apache-2.0 (self-test ${total} cases)`,
  );
}

/**
 * Run as a script, not imported. Both sides go through realpath, so an invocation through a symlink
 * or a differently spelt path still runs main() instead of exiting 0 having checked nothing.
 */
function invokedDirectly() {
  if (!process.argv[1]) return false;
  try {
    return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
}
if (invokedDirectly()) main();

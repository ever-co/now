#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Does any page call an operated agent by the two-word brand that was ruled out?
 *
 * The category is "operated agents" and the mark is the label "Ops", read as "Operated" (ruling
 * D117). "Managed Agent" — capitalised, as a product name — is a different company's
 * product, and a page that used it would be naming ours after theirs. The phrase is the obvious one
 * to reach for, which is exactly why it needs a gate rather than a note: every later sentence
 * about Ever Ops's agents is a chance to write it again.
 *
 * # What it looks for
 *
 * The phrase as a NAME: "Managed Agent" or "Managed Agents" with both words capitalised (or the
 * whole phrase in capitals). Lower-case prose — "a managed agent", "agents are managed" — is
 * ordinary English and passes; the rule is about the brand.
 *
 * Between the two words, anything a reader sees as a space or a hyphen: whitespace of any kind,
 * a LINE BREAK included (the formatter wraps long JSX text, and `Managed` ending one line with
 * `Agents` opening the next still renders as the phrase), `&nbsp;` and its numeric spellings, a
 * `\u00a0` escape inside a string, and JSX's `{" "}`. The match runs over the whole file, not line
 * by line, for the line break's sake.
 *
 * # Where it looks
 *
 * What a reader can see in `apps/web/src`: string literals, template literals and JSX text, with
 * comments stripped by `check-reader-copy.mjs`'s scanner (a comment explaining the rule is not
 * copy). Test files are skipped, because a test asserting the phrase is ABSENT has to spell it.
 *
 * That scanner reads `//` outside a string as a line comment, which JSX text breaks: in
 * `<p>See https://ever.example — …</p>` the URL is text, and the rest of the line would have
 * been blanked unseen. So a `://` is masked before stripping (same length, so every line number
 * holds). The one thing that costs is a real line comment written straight after a colon
 * (`a ?b ://c`), which is then scanned as if it were copy: a gate that can only report too much.
 *
 * # It proves it read something
 *
 * A walk that opened nothing passes everything. So the real run refuses a scan that opened fewer
 * than {@link MIN_SOURCES} files, or never opened {@link KNOWN_SOURCE} — the module that draws
 * the Operated badge, and so the first place the brand would land.
 *
 * Run with `--self-test` to prove it can fail: it plants a dirty fixture tree beside a clean one,
 * walks both with the same walker the real run uses, and requires exactly the dirty files back.
 */
import { mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

import { stripComments } from "./check-reader-copy.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** The public app — the same tree the reader-copy gate guards. */
const PUBLIC_APP = "apps/web/src";

/** The fewest source files a real scan of the app may open (it opens about 140). */
export const MIN_SOURCES = 100;

/** A file the real scan must have opened: the badges component, where Operated is named. */
export const KNOWN_SOURCE = "profile/badges.ts";

const RED = "[31m";
const GREEN = "[32m";
const OFF = "[0m";

/**
 * What reads as a space or a hyphen between the two words: whitespace (line breaks included), a
 * hyphen, `&nbsp;` / `&#160;` / `&#xA0;`, a `\u00a0` or `\xa0` escape, and a JSX `{" "}`.
 */
const TICK = "`";
const GAP = String.raw`(?:[\s-]|&nbsp;|&#0*160;|&#[xX]0*[aA]0;|\\u00[aA]0|\\x[aA]0|\{\s*(?:"\s*"|'\s*'|${TICK}\s*${TICK})\s*\})+`;

/** "Managed Agent(s)" as a name: each word capitalised, or the whole phrase in capitals. */
const BRAND = new RegExp(String.raw`\b(?:Managed|MANAGED)${GAP}(?:Agents?|AGENTS?)\b`, "g");

/**
 * `src` with every `://` masked, so the comment stripper cannot take a URL in JSX text for a line
 * comment. Same length, so line numbers survive.
 *
 * @param {string} src
 * @returns {string}
 */
function maskUrls(src) {
  return src.replaceAll("://", ":\u0001\u0001");
}

/**
 * Every place the brand is named outside a comment: the line it starts on, and the text it spans
 * (a wrapped phrase reported on one line, its whitespace collapsed).
 *
 * @param {string} src
 * @returns {{ line: number, text: string }[]}
 */
export function brandMentions(src) {
  const code = stripComments(maskUrls(src));
  const lines = src.split("\n");
  /** @type {{ line: number, text: string }[]} */
  const hits = [];
  for (const match of code.matchAll(BRAND)) {
    const start = code.slice(0, match.index).split("\n").length;
    const end = start + match[0].split("\n").length - 1;
    const text = lines
      .slice(start - 1, end)
      .join(" ")
      .replace(/\s+/g, " ")
      .trim()
      .slice(0, 140);
    hits.push({ line: start, text });
  }
  return hits;
}

/**
 * Every source file a reader's copy can come from, under `dir`: TypeScript, JavaScript (the live
 * scripts ship their own strings) — and not tests.
 *
 * @param {string} dir
 * @returns {string[]}
 */
export function sources(dir) {
  return readdirSync(dir, { recursive: true, encoding: "utf8" })
    .filter((name) => /\.(?:tsx?|m?js)$/.test(name) && !/\.test\.(?:tsx?|m?js)$/.test(name))
    .map((name) => join(dir, name))
    .sort();
}

/**
 * Every file the walk opened under `dir`, and the offending ones, each with its hits.
 *
 * @param {string} dir
 * @returns {{ files: string[], offenders: { file: string, hits: { line: number, text: string }[] }[] }}
 */
export function scan(dir) {
  const files = sources(dir);
  const offenders = files
    .map((file) => ({ file, hits: brandMentions(readFileSync(file, "utf8")) }))
    .filter((entry) => entry.hits.length > 0);
  return { files, offenders };
}

/**
 * Why a scan of the app proves nothing, or `[]`: too few files opened, or the known one missed.
 *
 * @param {string} dir
 * @param {string[]} files
 * @returns {string[]}
 */
export function coverageProblems(dir, files) {
  const problems = [];
  if (files.length < MIN_SOURCES) {
    problems.push(
      `the scan opened ${files.length} source files under ${relative(ROOT, dir) || dir}, fewer than ` +
        `${MIN_SOURCES}: it is not reading the app`,
    );
  }
  if (!files.includes(join(dir, KNOWN_SOURCE))) {
    problems.push(
      `the scan never opened ${KNOWN_SOURCE}, the component that names the Operated badge`,
    );
  }
  return problems;
}

function selfTest() {
  const problems = [];
  const check = (what, ok) => {
    if (!ok) problems.push(what);
  };

  // The dirty fixture: a tree with the brand in every place a reader sees copy, beside files that
  // must pass. Written fresh each run, so the self-test cannot pass against a fixture that drifted.
  const fixture = mkdtempSync(join(tmpdir(), "managed-agent-copy-"));
  try {
    const write = (name, body) => {
      const path = join(fixture, name);
      mkdirSync(dirname(path), { recursive: true });
      writeFileSync(path, body, "utf8");
      return path;
    };
    const dirty = [
      write(
        "routes/jsx-text.tsx",
        "export const Page = () => <p>Hire one of our Managed Agents</p>;\n",
      ),
      write("profile/string.ts", 'export const BADGE = "Managed Agent";\n'),
      write("live/shipped.js", "el.title = `A MANAGED AGENT runs it`;\n"),
      write("deep/nested/hyphen.ts", 'const x = 1;\nexport const y = "Managed-Agents for hire";\n'),
      // JSX text the formatter wrapped between the two words.
      write(
        "routes/wrapped.tsx",
        "export const Page = () => (\n  <p>\n    Hire one of our Managed\n    Agents, today.\n  </p>\n);\n",
      ),
      // A URL earlier on the line: its `//` is text, not a comment that hides the rest.
      write(
        "routes/url-first.tsx",
        "export const Page = () => <p>See https://ever.example/agents for our Managed Agents</p>;\n",
      ),
      write("routes/nbsp.tsx", "export const Page = () => <p>Our Managed&nbsp;Agents</p>;\n"),
      write("routes/jsx-space.tsx", 'export const Page = () => <p>Our Managed{" "}Agents</p>;\n'),
      write("profile/escape.ts", 'export const S = "Managed\\u00a0Agent";\n'),
    ];
    write(
      "profile/comment.ts",
      '// Never call these Managed Agents: it was ruled out.\n/* Managed\n   Agent is not ours. */\nexport const BADGE = "Operated";\n',
    );
    write(
      "profile/prose.ts",
      'export const NOTE = "a managed agent is still an agent, and agents are managed";\n',
    );
    write(
      "routes/url-prose.tsx",
      "export const Page = () => <p>See https://ever.example for operated agents, managed well</p>;\n",
    );
    write(
      "routes/two-cells.tsx",
      "export const Row = () => (\n  <>\n    <dt>Managed</dt>\n    <dd>Agents: 3</dd>\n  </>\n);\n",
    );
    write("profile/badge.test.ts", 'expect(html).not.toContain("Managed Agent");\n');
    write("styles/page.css", ".managed-agent { color: red }\n");

    const walked = scan(fixture);
    const found = walked.offenders.map((entry) => entry.file);
    check(
      `the dirty fixture reports exactly its ${dirty.length} dirty files (found ${found.length}: ${found
        .map((file) => relative(fixture, file))
        .join(", ")})`,
      JSON.stringify(found) === JSON.stringify([...dirty].sort()),
    );
    const lineOf = (name) =>
      walked.offenders.find((entry) => entry.file.endsWith(name))?.hits[0]?.line;
    check(
      "the report names the LINE, which is what a reader has to go and fix",
      lineOf("hyphen.ts") === 2,
    );
    check("a wrapped phrase is reported on the line it starts on", lineOf("wrapped.tsx") === 3);
    // The coverage floor can fail: the fixture is a dozen files and has no badges component.
    check(
      "a scan that opened too few files, and not the known one, is refused",
      coverageProblems(fixture, walked.files).length === 2,
    );
  } finally {
    rmSync(fixture, { recursive: true, force: true });
  }

  check("a brand in a line comment is not copy", brandMentions("// Managed Agents\n").length === 0);
  check(
    "a brand inside a string survives a comment delimiter in the same string",
    brandMentions('const s = "https://x.example/ Managed Agent";\n').length === 1,
  );
  check("the singular is caught", brandMentions('const s = "Managed Agent";\n').length === 1);
  check("lower-case prose passes", brandMentions('const s = "managed agents";\n').length === 0);
  check(
    "a line break between the words is caught",
    brandMentions("<p>Managed\n  Agents</p>\n").length === 1,
  );
  check(
    "a URL earlier in JSX text does not hide the brand after it",
    brandMentions("<p>https://x.example Managed Agents</p>\n").length === 1,
  );
  check("&nbsp; is caught", brandMentions("<p>Managed&nbsp;Agents</p>\n").length === 1);
  check('JSX {" "} is caught', brandMentions('<p>Managed{" "}Agents</p>\n').length === 1);

  // The clean control on the real tree: a gate that fires on the codebase it guards is a broken
  // push, not a finding — and a walk that read nothing is not a clean tree.
  const app = join(ROOT, PUBLIC_APP);
  const real = scan(app);
  check(
    `no rendered string in the app names the brand (found ${real.offenders.length})`,
    real.offenders.length === 0,
  );
  for (const problem of coverageProblems(app, real.files)) check(problem, false);

  if (problems.length > 0) {
    for (const problem of problems) console.error(`${RED}SELF-TEST FAILED: ${problem}${OFF}`);
    for (const entry of real.offenders)
      console.error(`${RED}  ${relative(ROOT, entry.file)}${OFF}`);
    process.exit(1);
  }
  console.log(
    `${GREEN}managed-agent copy self-test ok: a dirty fixture tree (JSX text, a string, a shipped ` +
      `script, a hyphenated plural two folders down, a wrapped phrase, a URL before it, &nbsp;, ` +
      `{" "}, a \\u00a0 escape) reported file by file and line by line, beside clean files that ` +
      `must pass (comments, lower-case prose, a URL before prose, two table cells, a test, a ` +
      `stylesheet); the coverage floor refusing that small tree; and the whole app (` +
      `${real.files.length} files) as the clean control${OFF}`,
  );
}

// Importing this file must not run the check, so `brandMentions` and `scan` stay callable.
const RUN_AS_SCRIPT =
  process.argv[1] !== undefined && /check-managed-agent-copy\.mjs$/.test(process.argv[1]);

if (RUN_AS_SCRIPT && process.argv.includes("--self-test")) {
  selfTest();
  process.exit(0);
}

if (RUN_AS_SCRIPT) {
  const app = join(ROOT, PUBLIC_APP);
  const { files, offenders } = scan(app);
  const coverage = coverageProblems(app, files);
  for (const problem of coverage) console.error(`${RED}MANAGED AGENT COPY: ${problem}${OFF}`);
  for (const entry of offenders) {
    for (const hit of entry.hits) {
      console.error(
        `${RED}MANAGED AGENT COPY: ${relative(ROOT, entry.file).replaceAll("\\", "/")}:${hit.line} ` +
          `names the brand:${OFF}\n    ${hit.text}`,
      );
    }
  }
  if (offenders.length > 0) {
    console.error(
      `${RED}\nEver Now's agents run by a person through Ever Ops are "operated agents", and the mark is ` +
        `the label "Ops", read as "Operated". Say that instead.${OFF}`,
    );
  }
  if (coverage.length > 0 || offenders.length > 0) process.exit(1);
  console.log(
    `${GREEN}managed-agent copy: no rendered string names the brand (${files.length} files)${OFF}`,
  );
}

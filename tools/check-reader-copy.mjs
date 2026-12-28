#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Does any page say `(D34)` or `(spec 003 US4.2)` OUT LOUD, to a reader?
 *
 * The decision log and the specs are private. `D34` resolves to nothing a visitor can look up, so
 * a sentence that ends in one is a sentence that stops making sense exactly where it was trying
 * hardest to be trustworthy. The canonical copy rules say it in fewer words: *"No defined terms.
 * No cross-references a reader has to follow. Nothing that needs a second read."*
 *
 * The same rule covers every page: it carries exactly what a reader needs, and none of the text
 * written while the platform was a prototype. That text was
 * live on the profile page, the surface the rule was written for. A buyer on the point of
 * committing money read:
 *
 *     Late bids can extend the close, but never past the hard stop above — the cap is disclosed
 *     because an undisclosed one is a sniping window (spec 003 US4.2).
 *
 * # Why a checker rather than four edits
 *
 * Because the four edits are the easy half and they do not stay done. Every one of these strings
 * was written by someone doing the right thing — citing the ruling that made them write it — and
 * the habit that produced them is a good habit that this repo wants more of. Nine hundred of these
 * citations are in COMMENTS, where they belong and where they are the reason this codebase can be
 * read at all. The bug is not the citation, it is the citation crossing into a rendered string.
 *
 * So the rule is exactly that boundary, and it is enforced where boundaries hold: in a gate. A
 * comment may cite anything. A string a reader can see may not.
 *
 * # How it decides what a reader can see
 *
 * It strips comments the way the language does — line comments, block comments, and neither
 * inside a string — and then looks for the citation shapes in what is left. What is left is code:
 * string literals, template literals and JSX text. An identifier in real code does not look like
 * `(D34)`, so there is nothing to disambiguate.
 *
 * Stripping is the entire correctness of this file, so it is stripped with a scanner rather than
 * with a regular expression: `"/* not a comment *&#47;"` inside a string is a string, and a `//` in a
 * URL is not a comment. Both appear in this repo.
 *
 * Run with `--self-test` to prove it can fail.
 */
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/**
 * The PUBLIC app, and only the public app.
 *
 * `apps/admin` is the staff console. Its readers are the people who hold the decision log, and to
 * them "(D97 §2)" is the most useful thing a sentence about a scope grant can say — it is a
 * citation to a document they can open, which is exactly what makes it wrong on a seller's page
 * and right on theirs. Widening this gate to the admin app would not be stricter, it would be a
 * gate that is wrong about who is reading.
 */
const PUBLIC_APP = "apps/web/src";

const RED = "[31m";
const GREEN = "[32m";
const OFF = "[0m";

/**
 * The citation shapes, as they are actually written in this repo.
 *
 * Anchored on the opening parenthesis, because that is what makes a citation a citation rather
 * than prose: "D34" alone could be a room number, a chess move or a seller's handle, and a rule
 * that fired on it would be a rule people route around.
 *
 *  - `(D34)`, `(D9)`, `(D34 §2)`, `(D45 §3)` — decision-log rulings.
 *  - `(spec 003 US4.2)`, `(spec 018 FR-008)`, `(018 FR-076)` — spec citations, with or without
 *    the word "spec".
 *  - `(doc 06 §5)`, `(review A8)` — the two other internal registers that have leaked before.
 */
const CITATIONS = [
  { name: "a decision-log ruling", re: /\(D\d{1,3}(\s|§|,|\)|$)/ },
  { name: "a spec citation", re: /\((spec\s+)?\d{3}\s+(US|FR)[-\d.]/i },
  { name: "a spec citation", re: /\(spec\s+\d{3}/i },
  { name: "an internal doc reference", re: /\(doc\s+\d{2}\b/i },
  { name: "an internal review reference", re: /\(review\s+[A-Z]\d/ },
];

/**
 * Source with every comment replaced by spaces of the same length.
 *
 * Same length so the line and column of everything after a comment is unchanged — a report that
 * named the wrong line would send a reader to the wrong string, and this file's only job is to
 * point at one.
 *
 * @param {string} src
 * @returns {string}
 */
export function stripComments(src) {
  let out = "";
  let i = 0;
  while (i < src.length) {
    const two = src.slice(i, i + 2);
    if (two === "//") {
      const end = src.indexOf("\n", i);
      const stop = end === -1 ? src.length : end;
      out += " ".repeat(stop - i);
      i = stop;
      continue;
    }
    if (two === "/*") {
      const end = src.indexOf("*/", i + 2);
      const stop = end === -1 ? src.length : end + 2;
      // Newlines are KEPT so line numbers survive a block comment; everything else becomes space.
      for (let k = i; k < stop; k++) out += src[k] === "\n" ? "\n" : " ";
      i = stop;
      continue;
    }
    // A string carries its contents through untouched — including anything that looks like a
    // comment delimiter, which is the whole reason this is a scanner.
    //
    // 🛑 A quote is only an opener if its PARTNER is on the same line. That single bound is what
    // makes this safe on real TSX, and it was added because the naive version was wrong on this
    // repo in two ways at once:
    //
    //   - `.replace(/'/g, "&#39;")` in `market/view.ts`. The `'` inside a regex literal opened a
    //     string that ran on for hundreds of characters and ate the next JSDoc block whole, so
    //     every citation in that comment was reported as reader-facing. Telling a regex literal
    //     from a division needs the previous token, and getting that wrong is a worse bug than
    //     the one it fixes.
    //   - An apostrophe in JSX text — `today's total is your rank` — does exactly the same thing.
    //
    // Both are line-local. A `"` or `'` string in JavaScript cannot contain a raw newline, so a
    // quote with no partner before the line ends is not a string opener: it is an apostrophe, or
    // it is inside a regex. Emitting it as an ordinary character is then not a heuristic, it is
    // the language's own rule. Template literals DO span lines, so a backtick keeps scanning.
    if (two[0] === '"' || two[0] === "'" || two[0] === "`") {
      const quote = two[0];
      const limit = quote === "`" ? src.length : (src.indexOf("\n", i) ?? src.length);
      const end = closingQuote(src, i + 1, quote, limit === -1 ? src.length : limit);
      if (end === -1) {
        // No partner on this line: an apostrophe or a regex's quote, not a string.
        out += src[i];
        i++;
        continue;
      }
      out += src.slice(i, end + 1);
      i = end + 1;
      continue;
    }
    out += src[i];
    i++;
  }
  return out;
}

/**
 * The index of the quote that closes the one at `from - 1`, or `-1` when there is none before
 * `limit`. Backslash escapes the next character, the closing quote included.
 *
 * @param {string} src
 * @param {number} from
 * @param {string} quote
 * @param {number} limit
 * @returns {number}
 */
function closingQuote(src, from, quote, limit) {
  for (let i = from; i < limit; i++) {
    if (src[i] === "\\") {
      i++;
      continue;
    }
    if (src[i] === quote) return i;
  }
  return -1;
}

/**
 * Every citation that survives comment-stripping, with the line it is on.
 *
 * @param {string} src
 * @returns {{ line: number, text: string, what: string }[]}
 */
export function readerFacingCitations(src) {
  const lines = stripComments(src).split("\n");
  /** @type {{ line: number, text: string, what: string }[]} */
  const hits = [];
  lines.forEach((line, index) => {
    for (const { name, re } of CITATIONS) {
      const found = line.match(re);
      if (found) {
        hits.push({ line: index + 1, text: line.trim().slice(0, 140), what: name });
        break;
      }
    }
  });
  return hits;
}

/** Every `.ts`/`.tsx` under a directory, excluding tests — a test may name any ruling it likes. */
function sources(dir) {
  return readdirSync(dir, { recursive: true, encoding: "utf8" })
    .filter((name) => /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name))
    .map((name) => join(dir, name))
    .sort();
}

function selfTest() {
  const problems = [];
  const check = (what, ok) => {
    if (!ok) problems.push(what);
  };

  check(
    "a ruling cited in a LINE comment is invisible to a reader and allowed",
    readerFacingCitations("// the board is a daily contest (D34)\nconst x = 1;\n").length === 0,
  );
  check(
    "a ruling cited in a BLOCK comment is allowed",
    readerFacingCitations("/**\n * The board is a daily contest (D34).\n */\nconst x = 1;\n")
      .length === 0,
  );
  // 🔴 THE case: a ruling cited in a string every seller profile renders.
  check(
    "a ruling cited in a rendered string is caught",
    readerFacingCitations(
      'const note = "the cap is disclosed because an undisclosed one is a sniping window (spec 003 US4.2).";\n',
    ).length === 1,
  );
  check(
    "…and the second one, from the dashboard",
    readerFacingCitations('const note = "Boards disclose that rank is paid (D34).";\n').length ===
      1,
  );
  check(
    "a ruling in JSX text is caught, since a reader reads that too",
    readerFacingCitations("const el = <p>paid rank is how buyers find you (D34)</p>;\n").length ===
      1,
  );
  check(
    "the report names the LINE, because that is what a reader has to go and fix",
    readerFacingCitations('const a = 1;\nconst b = 2;\nconst c = "rank is paid (D34)";\n')[0]
      ?.line === 3,
  );
  // Line numbers must survive a multi-line comment above the offence, or the report sends
  // somebody to the wrong string.
  check(
    "a block comment above the offence does not shift the reported line",
    readerFacingCitations('/*\n * a note (D34)\n * more\n */\nconst c = "rank is paid (D34)";\n')[0]
      ?.line === 5,
  );
  // The false positives, both of which are real content in this repo.
  check(
    "a comment delimiter INSIDE a string does not eat the rest of the file",
    readerFacingCitations('const url = "https://now.ever.co/docs";\nconst n = "paid (D34)";\n')
      .length === 1,
  );
  check(
    "a block-comment delimiter inside a string is a string",
    readerFacingCitations('const s = "/* not a comment */";\nconst n = "paid (D34)";\n').length ===
      1,
  );
  check(
    "prose that merely contains a capital D and a number is not a citation",
    readerFacingCitations('const s = "Room D34 on the second floor";\n').length === 0,
  );
  check(
    "a bare decision id with no parenthesis is left alone",
    readerFacingCitations('const s = "the D34 board rule";\n').length === 0,
  );
  // The clean control on the real tree: a gate that fires on the codebase it guards is a broken
  // push, not a finding.
  const offenders = [];
  for (const dir of [PUBLIC_APP]) {
    let files = [];
    try {
      files = sources(join(ROOT, dir));
    } catch {
      continue;
    }
    for (const file of files) {
      if (readerFacingCitations(readFileSync(file, "utf8")).length > 0) offenders.push(file);
    }
  }
  check(
    `no rendered string in the app cites an internal id (found ${offenders.length})`,
    offenders.length === 0,
  );

  if (problems.length > 0) {
    for (const problem of problems) console.error(`${RED}SELF-TEST FAILED: ${problem}${OFF}`);
    if (offenders.length > 0) for (const f of offenders) console.error(`${RED}  ${f}${OFF}`);
    process.exit(1);
  }
  console.log(
    `${GREEN}reader-copy self-test ok: 12 cases — a ruling in a line comment and in a block ` +
      `comment (both allowed, because that is where 900 of them correctly live), the three ` +
      `strings that shipped to readers, the line number surviving a block comment above the ` +
      `offence, the two string-versus-comment false positives this repo really contains, prose ` +
      `that merely looks like a citation, and the whole app as the clean control${OFF}`,
  );
}

// Importing this file must not run the check. `stripComments` and `readerFacingCitations` are
// exported so a test — or a person debugging a false positive — can call them, and a module that
// scanned the tree and called `process.exit` on import would make that impossible.
const RUN_AS_SCRIPT =
  process.argv[1] !== undefined && /check-reader-copy\.mjs$/.test(process.argv[1]);

if (RUN_AS_SCRIPT && process.argv.includes("--self-test")) {
  selfTest();
  process.exit(0);
}

let bad = 0;
if (RUN_AS_SCRIPT) {
  for (const dir of [PUBLIC_APP]) {
    let files = [];
    try {
      files = sources(join(ROOT, dir));
    } catch {
      continue;
    }
    for (const file of files) {
      for (const hit of readerFacingCitations(readFileSync(file, "utf8"))) {
        bad++;
        console.error(
          `${RED}READER COPY: ${relative(ROOT, file).replaceAll("\\", "/")}:${hit.line} renders ` +
            `${hit.what} to a reader:${OFF}\n    ${hit.text}`,
        );
      }
    }
  }
  if (bad > 0) {
    console.error(
      `${RED}\n${bad} rendered string(s) cite an internal id. The decision log and the specs are ` +
        `private: to a visitor these resolve to nothing. Say the REASON in the reader's own terms ` +
        `and keep the citation in the comment beside it, which is where the rest of this repo ` +
        `puts it.${OFF}`,
    );
    process.exit(1);
  }
  console.log(`${GREEN}reader copy: no rendered string cites an internal ruling or spec id${OFF}`);
}

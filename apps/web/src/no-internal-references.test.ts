// SPDX-License-Identifier: Apache-2.0
/**
 * No ruling number, spec id or document reference reaches a reader.
 *
 * ## What this is for
 *
 * This codebase cites its own decision log constantly and correctly: a comment saying "D36: no
 * purchase control without a concrete slot datetime" is the reason the code below it exists. That
 * discipline is worth more than it costs.
 *
 * The cost, when it escapes, is a sentence like these — every one of which was live on a surface
 * a person uses, and each one written by somebody who had the decision log open:
 *
 *   - "the cap is disclosed because an undisclosed one is a sniping window (spec 003 US4.2)"
 *     — on the auction facts, above the bid form.
 *   - "No confirmed start and end yet, so nothing is for sale (D36)"
 *     — on a seller's own listing panel, explaining why their market sells nothing.
 *   - "Claim rank on a board — paid rank is how buyers find you (D34)."
 *     — the last box of a brand-new seller's onboarding checklist.
 *   - "Boards disclose that rank is paid (D34)."
 *     — above the form where a seller spends money on rank.
 *
 * A citation is not a shorthand a reader can expand. In every one of those the number was doing
 * the work of a clause the reader needed, and deleting it without writing that clause would have
 * left a worse sentence than either.
 *
 * ## How it decides what a reader can see
 *
 * By stripping the comments and looking at what is left, which is the same instrument
 * `shell/copy.test.ts` uses and for the same reason: the text a visitor reads is JSX and string
 * literals, not a constants module. The stripper is the part that has to be right, so it is
 * tested against its own known-bad and known-good controls below — a stripper that ate too much
 * would make this whole file green for the wrong reason, and that is the failure mode a gate on
 * absence always has.
 *
 * ## What is deliberately exempt
 *
 * `routes/docs/**` is written FOR developers and agents. An endpoint path, an HTTP status, an
 * environment variable name and a header name are the subject matter there, not a leak. The
 * patterns below are about Ever Now's INTERNAL decision and specification numbering, which no reader
 * of any page has access to — so nothing is exempt from those, docs included.
 */

import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";

import { describe, expect, it } from "vitest";

const SRC = path.resolve(__dirname);

/**
 * Ever Now's internal numbering, in the shapes it is actually written in.
 *
 * `\bD\d{1,3}\b` is the risky one and is deliberately kept: it can match a real word ("D3" in a
 * product name), and the fix for that day is an exemption with a reason attached rather than a
 * looser pattern that stops catching "(D36)".
 */
const INTERNAL = [
  { name: "a ruling number", re: /\bD\d{1,3}\b/ },
  { name: "a clarification number", re: /\bC\d{2}\b/ },
  { name: "a spec id", re: /\bspec \d{3}\b/i },
  { name: "a requirement id", re: /\b(?:FR|NFR)-\d{2,3}\b/ },
  { name: "a user-story id", re: /\bUS\d(?:\.\d)?\b/ },
  { name: "a research-doc reference", re: /\bdoc \d{2}\b/i },
];

/**
 * Source with every comment removed — of all four kinds this codebase writes.
 *
 * Order matters and is the whole trick. Block comments go FIRST, which covers plain `/* … *\/`
 * and the inside of a JSX `{/* … *\/}` in one pass; trying to match the braced form first lets a
 * brace whose matching `}` does not immediately follow the `*\/` run the pattern on past the end
 * of the comment. The stray braces it leaves behind are harmless —
 * they carry no words.
 *
 * HTML comments are stripped too. Several string-renderer modules embed `<!-- … -->` in the
 * markup they build, and those explain the markup to whoever is reading the file; a browser never
 * renders one, so it is a comment for this gate's purposes exactly as `/* … *\/` is.
 *
 * A line comment is matched only where the `//` follows start-of-line, whitespace, or an opening
 * bracket — which is what keeps `https://now.ever.co` intact, since that `//` follows a colon.
 *
 * All of it has controls in both directions in the last test of this file. A stripper that ate
 * too much would make every assertion here green over the exact strings they exist to catch, and
 * that is the failure mode a gate on absence always has.
 */
function stripComments(source: string): string {
  // Every replacement keeps the newlines it consumed, so a reported line number is the line
  // number in the file. Without this the offender list points at lines that moved when the
  // comments above them were deleted — which sends a reader to the wrong sentence and, worse,
  // makes the report look like nonsense and the gate look broken.
  const blanked = (match: string) => "\n".repeat((match.match(/\n/g) ?? []).length);
  return (
    source
      .replace(/<!--[\s\S]*?-->/g, blanked)
      .replace(/\/\*[\s\S]*?\*\//g, blanked)
      // A function replacer here too, and not `"$1"`: a `$` in a replacement string is a
      // substitution sigil, and this codebase has already been bitten by one splicing a whole file
      // into itself.
      .replace(/(^|[\s([{,;])\/\/[^\n]*/gm, (_match, before: string) => before)
  );
}

/** Every source file under `src/`, tests excluded — a test is not a surface. */
function sourceFiles(dir: string): string[] {
  const found: string[] = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      found.push(...sourceFiles(full));
      continue;
    }
    if (!/\.(ts|tsx|js)$/.test(entry.name)) continue;
    if (/\.test\.(ts|tsx)$/.test(entry.name)) continue;
    found.push(full);
  }
  return found;
}

const FILES = sourceFiles(SRC);

describe("no internal reference reaches a reader", () => {
  it("found the sources to check — the control for every absence below", () => {
    // A gate over an empty file list is the emptiest kind of green. The numbers are loose bounds
    // on purpose: they exist to prove the walk worked, not to pin the file count.
    expect(FILES.length).toBeGreaterThan(40);
    expect(FILES.some((f) => f.endsWith("view.ts"))).toBe(true);
  });

  it.each(INTERNAL)("no page carries $name", ({ re }) => {
    const offenders: string[] = [];
    for (const file of FILES) {
      const code = stripComments(readFileSync(file, "utf8"));
      for (const [index, line] of code.split("\n").entries()) {
        if (re.test(line)) {
          offenders.push(`${path.relative(SRC, file)}:${index + 1}: ${line.trim().slice(0, 120)}`);
        }
      }
    }
    expect(offenders, offenders.join("\n")).toEqual([]);
  });

  /**
   * The known-bad controls: each of the four sentences this gate was written after, asserted to
   * trip it. Without these, a pattern that had been quietly loosened would leave every assertion
   * above passing over the exact strings they exist to catch.
   */
  it("would catch every sentence it was written for", () => {
    const shipped = [
      "the cap is disclosed because an undisclosed one is a sniping window (spec 003 US4.2)",
      "No confirmed start and end yet, so nothing is for sale (D36)",
      "Claim rank on a board — paid rank is how buyers find you (D34).",
      "Boards disclose that rank is paid (D34).",
    ];
    for (const sentence of shipped) {
      expect(
        INTERNAL.some(({ re }) => re.test(sentence)),
        sentence,
      ).toBe(true);
    }
  });

  /**
   * The stripper's own controls, in both directions — the half that decides whether this file is
   * evidence or theatre.
   */
  it("strips comments without eating the page", () => {
    // It removes: block, JSX-expression and line comments, each of which legitimately cites a
    // ruling number and must not trip the gate.
    expect(stripComments("/* D36: the rule */ const a = 1;")).not.toMatch(/D36/);
    expect(stripComments("{/* D36 lives here */}\n<p>hello</p>")).not.toMatch(/D36/);
    expect(stripComments("const a = 1; // D36 again")).not.toMatch(/D36/);
    // It does NOT remove: the strings and text a reader sees, including one that merely looks
    // like a comment because it contains a slash.
    expect(stripComments('const s = "nothing is for sale (D36)";')).toMatch(/D36/);
    expect(stripComments("<p>rank is paid (D34)</p>")).toMatch(/D34/);
    // And it leaves a URL alone — the `//` there follows a colon, not whitespace.
    expect(stripComments('href="https://now.ever.co/tags"')).toContain("https://now.ever.co/tags");
  });
});

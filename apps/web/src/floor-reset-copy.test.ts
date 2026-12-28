// SPDX-License-Identifier: Apache-2.0
/**
 * No page promises a floor reset under the $5 minimum sale.
 *
 * ## Why this exists
 *
 * D9 let a seller reset their floor "to ANY value — lower (even $1)". D55 puts a $5 minimum on
 * every sale, and `PUT /v1/sellers/{seller}/floor` answers 422 under it, exactly as the listing
 * route does. A served page that still promised the D9 rule would do it in a sentence a seller
 * reads while deciding what to charge, for example:
 *
 *   - `/pricing`: "You can reset your floor yourself at any time, to any number"
 *   - `/sell`: "You can reset it yourself, to anything, at any time"
 *   - `/manifesto`: "you can reset yours, to anything, any time"
 *
 * A rule change in the API and its docs touches none of these unless something ties the sentence
 * to the rule. This is that tie.
 *
 * ## How it decides
 *
 * The set is derived from the source, not listed from memory: every sentence of reader-visible
 * text under `src/` that says "reset" and describes the amount as unbounded ("to any", "to
 * anything", "any value", "higher or lower", "even $1") must also name the $5 minimum. Comments
 * are stripped first, because the rule is quoted in them. Sentences are taken with JSX's line
 * wrapping collapsed, since `/pricing`'s sentence broke across two source lines between "to any"
 * and "number".
 *
 * A gate on absence is green over an empty scan, so it carries three controls: the pages the
 * sentences live on are asserted to still say the minimum (proof the scan reads them), the three
 * shipped sentences are asserted to trip the rule, and the corrected ones are asserted not to.
 */

import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";

import { describe, expect, it } from "vitest";

const SRC = path.resolve(__dirname);

/**
 * Source with its comments removed, newlines kept. The same instrument, and the same order, as
 * `no-internal-references.test.ts`, whose controls prove it leaves JSX text and string literals
 * alone: HTML comments, then block comments (which covers JSX `{/* … *\/}`), then line comments
 * whose `//` follows whitespace or an opening bracket, so a URL survives.
 */
function stripComments(source: string): string {
  const blanked = (match: string) => "\n".repeat((match.match(/\n/g) ?? []).length);
  return source
    .replace(/<!--[\s\S]*?-->/g, blanked)
    .replace(/\/\*[\s\S]*?\*\//g, blanked)
    .replace(/(^|[\s([{,;])\/\/[^\n]*/gm, (_match, before: string) => before);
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

/**
 * The sentences of a piece of source that talk about a reset, with whitespace collapsed so a
 * sentence wrapped across JSX lines is one string. A sentence ends at `.`, `!` or `?` followed by
 * whitespace, so "$5.00" and "foo.bar" do not split one.
 */
function resetSentences(source: string): string[] {
  return stripComments(source)
    .replace(/\s+/g, " ")
    .split(/(?<=[.!?])\s+/)
    .filter((sentence) => /\breset/i.test(sentence));
}

/** Words that describe the reset amount as having no lower bound. */
const UNBOUNDED =
  /\bto any(?:thing)?\b|\bany (?:value|number|amount|price)\b|\b(?:higher or lower|lower or higher)\b|\beven \$1\b/i;

/** The sentence names the minimum it is bounded by. */
const NAMES_MINIMUM = /\$5\b[^.]*\bminimum\b|\bminimum\b[^.]*\$5\b/i;

/** A reset sentence that promises more than the route allows. */
function promisesUnboundedReset(sentence: string): boolean {
  return UNBOUNDED.test(sentence) && !NAMES_MINIMUM.test(sentence);
}

const FILES = sourceFiles(SRC);

describe("no page promises a floor reset under the $5 minimum sale", () => {
  it("found the sources to check", () => {
    expect(FILES.length).toBeGreaterThan(40);
    expect(FILES.some((f) => f.endsWith(path.join("routes", "pricing.tsx")))).toBe(true);
  });

  it("no reset sentence anywhere under src/ describes the amount as unbounded without the minimum", () => {
    const offenders: string[] = [];
    for (const file of FILES) {
      for (const sentence of resetSentences(readFileSync(file, "utf8"))) {
        if (promisesUnboundedReset(sentence)) {
          offenders.push(`${path.relative(SRC, file)}: ${sentence.trim().slice(0, 160)}`);
        }
      }
    }
    expect(offenders, offenders.join("\n")).toEqual([]);
  });

  /**
   * The pages that carried the promise still tell a seller they can reset — and now say where the
   * floor stops. This is also the control for the absence above: if the scan could not see these
   * sentences, it could not see the ones it exists to catch.
   */
  it.each(["routes/pricing.tsx", "routes/sell/index.tsx", "routes/manifesto.tsx"])(
    // No dollar sign in this title: vitest reads `$name` in an `it.each` title as a placeholder.
    "%s says where a reset stops: the minimum sale",
    (file) => {
      const sentences = resetSentences(readFileSync(path.join(SRC, file), "utf8"));
      expect(
        sentences.some((s) => /\byou can reset\b/i.test(s) && NAMES_MINIMUM.test(s)),
        sentences.join("\n"),
      ).toBe(true);
    },
  );

  it("would catch each sentence it was written after, and passes the corrected ones", () => {
    // As shipped, including the source line break inside the /pricing sentence.
    const shipped = [
      "so buyers cannot wait a spike out. You can reset your floor yourself at any time, to any\n        number — the profile keeps showing what you last sold at either way, because that is a fact.",
      "You can reset it yourself, to anything, at any time — the page keeps showing what you last\n          sold at, because that is a fact and the gap between the two is information.",
      '"Prices only move up while you hold them — and you can reset yours, to anything, any time. What you last sold at stays on the page, because it happened."',
    ];
    for (const source of shipped) {
      expect(resetSentences(source).some(promisesUnboundedReset), source).toBe(true);
    }

    const corrected = [
      "You can reset your floor yourself at any time, higher or\n        lower, down to the $5 minimum sale — the profile keeps showing what you last sold at either\n        way, because that is a fact.",
      "You can reset it yourself at any time, higher or lower, down to the $5 minimum sale — the page keeps showing what you last sold at.",
      "and you can reset yours any time, down to the $5 minimum sale.",
    ];
    for (const source of corrected) {
      const sentences = resetSentences(source);
      expect(sentences.length, source).toBeGreaterThan(0);
      expect(sentences.some(promisesUnboundedReset), source).toBe(false);
    }

    // The rule lives in comments too; a citation of it is not a promise to a reader.
    expect(resetSentences("/* D9: reset to ANY value, even $1 */ const a = 1;")).toEqual([]);
    // And a reset sentence that says nothing about the amount is not an offender.
    expect(
      promisesUnboundedReset("A seller can reset the floor at the next auction boundary."),
    ).toBe(false);
  });
});

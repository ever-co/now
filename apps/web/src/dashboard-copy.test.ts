// SPDX-License-Identifier: Apache-2.0
/**
 * The dashboard's copy is product language, not the decision log.
 *
 * No internal identifier may render to signed-in users: not `(D34)` in the boards panel's money
 * paragraph or the onboarding checklist, not `(D36)` in the listing panel's no-slot fallback, not
 * `(D50)` in the wallet's hold explanation. None of them means anything to a reader: a ruling id is
 * for the people who change the code. This is a copy defect, which means any copy edit is free to
 * introduce it — so it needs a guard rather than a commit message.
 *
 * # Why a source scan and not a render
 *
 * The offending strings are JSX text nodes inside a SolidStart route whose data comes from server
 * queries; standing that up in a unit test would test the harness. The strings themselves are
 * static literals in the file, so the file is the honest thing to read.
 *
 * # Comments are the DESTINATION, not a violation
 *
 * Every citation kept out of a sentence lives in the comment beside it — that is the repository's
 * own convention and these files carry roughly thirty legitimate ones. So the scan strips comments
 * first, and the stripper is itself tested below (`describe("the stripper")`), because a stripper
 * that silently ate everything would make this whole file pass by finding nothing.
 */
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

const HERE = dirname(fileURLToPath(import.meta.url));

/**
 * The files whose strings a signed-in user reads. Scoped to the dashboard deliberately: a
 * repo-wide scan is a separate tool with a separate blast radius
 * (`tools/check-ui-ids.mjs`, still to be written).
 */
const SURFACES = [
  "routes/dashboard/index.tsx",
  "routes/dashboard/settings.tsx",
  "dashboard/summary.ts",
  "dashboard/attention.ts",
  "dashboard/bids.ts",
  "dashboard/lifecycle.ts",
  "dashboard/feedback.ts",
  "dashboard/refusal.ts",
  "dashboard/relay.ts",
  "dashboard/gauzy.ts",
  "dashboard/gauzy-panel.tsx",
] as const;

/** `(D34)`, `(D45 §3)`, `(spec 003 US4.2)`, `(doc 06 §8.12)` — an id a reader cannot resolve. */
const CITATION = /\((?:D\d{1,3}(?:[ .§][^)]*)?|spec \d{3}[^)]*|doc \d+[^)]*|US\d+\.\d+)\)/g;

/**
 * Source with its comments removed.
 *
 * Block comments go wholesale — that covers `/** … *\/` JSDoc and the `{/* … *\/}` form JSX uses,
 * which is a block comment inside braces. Line comments are removed ONLY when the `//` opens the
 * line, which is how every line comment in these files is written. The narrow rule is deliberate:
 * a greedy one would eat the `//` in a `https://` inside a string literal and take the rest of
 * that line with it — hiding exactly the kind of user-facing text this scan exists to read.
 */
function withoutComments(source: string): string {
  return source
    .replace(/\/\*[\s\S]*?\*\//g, " ")
    .split("\n")
    .filter((line) => !/^\s*\/\//.test(line))
    .join("\n");
}

describe("the stripper", () => {
  it("removes both comment forms and keeps the code between them", () => {
    const stripped = withoutComments(
      [
        'const a = "keep";',
        "/** doc (D34) */",
        "// line (D50)",
        "{/* jsx (D36) */}",
        "const b=1;",
      ].join("\n"),
    );
    expect(stripped).toContain('const a = "keep"');
    expect(stripped).toContain("const b=1");
    expect(stripped).not.toMatch(CITATION);
  });

  it("does not eat a URL in a string literal, which is how a greedy stripper hides copy", () => {
    // The failure this rule exists to prevent: `//` inside `https://` opening a "comment" that
    // swallows the rest of the line, including a citation sitting after it.
    const stripped = withoutComments(
      'const link = "https://now.ever.co/x"; const note = "see (D34)";',
    );
    expect(stripped).toContain("https://now.ever.co/x");
    expect(stripped).toMatch(CITATION);
  });
});

describe("no decision-log identifier renders to a signed-in user", () => {
  for (const file of SURFACES) {
    it(`${file} carries none outside its comments`, () => {
      const source = readFileSync(join(HERE, file), "utf8");
      // The control, per file and before the assertion: the scan must be reading real content.
      // A path typo, an empty read or a stripper that removed everything would otherwise pass
      // silently — the exact way an absence assertion lies.
      const stripped = withoutComments(source);
      expect(stripped.length).toBeGreaterThan(200);
      expect(stripped).toContain("export");
      expect(stripped.match(CITATION) ?? []).toEqual([]);
    });
  }

  it("would catch the four strings this test was written for", () => {
    // The known-dirty control. Every assertion above is also true of a regex that matches nothing;
    // these are the literal strings that shipped, so a broken pattern fails here first.
    for (const shipped of [
      "Boards disclose that rank is paid (D34).",
      "Claim rank on a board — paid rank is how buyers find you (D34).",
      "No confirmed start and end yet, so nothing is for sale (D36)",
      "a 72-hour hold measured against a 6-minute block would be absurd (D50), so the guard runs",
    ]) {
      expect(shipped).toMatch(CITATION);
    }
  });
});

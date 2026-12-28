#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Every tracked source file must actually be linted.
 *
 * `biome.json` ignores build output with negated globs. Those globs do not know the difference
 * between a directory and a file, so a pattern written to skip a generated FOLDER can silently stop
 * linting a real SOURCE FILE that happens to share the prefix — and silence is exactly the failure
 * mode you never notice.
 *
 * This is not hypothetical. the target-dash ignore exists because agents on this machine must give each
 * worktree its own cargo target dir (a shared CARGO_TARGET_DIR across branches gets poisoned), so
 * they are named `target-<lane>` and the bare target ignore walked straight into them: 424 errors reported
 * from a clean tree, which failed `tools/preflight.sh` for a defect nobody caused. Measured while
 * fixing that: the same pattern also stops linting `apps/web/src/claim-door/target-resolver.ts`
 * — a plausible neighbour of the `target.ts` that is already tracked in that directory.
 *
 * So the ignore stays broad, and this guard makes the cost visible: if a tracked file ever matches
 * one of these patterns, the build fails here and names it, rather than the file quietly going
 * unlinted for months.
 */
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** Extensions biome actually processes; a tracked .rs or .md being "ignored" means nothing. */
const LINTED = /\.(ts|tsx|js|jsx|mjs|cjs|json|jsonc|css)$/;

/**
 * Glob -> RegExp, for the subset biome's `files.includes` uses. double-star crosses separators, single-star does
 * not, and everything else is literal. Deliberately small: this reads one config we control, not
 * arbitrary user input.
 */
function globToRegExp(glob) {
  let out = "^";
  for (let i = 0; i < glob.length; i++) {
    const c = glob[i];
    if (c === "*") {
      if (glob[i + 1] === "*") {
        // `**/` may match zero segments, so the slash is optional.
        if (glob[i + 2] === "/") {
          out += "(?:.*/)?";
          i += 2;
        } else {
          out += ".*";
          i += 1;
        }
      } else {
        out += "[^/]*";
      }
    } else if (c === "?") out += "[^/]";
    else out += c.replace(/[.+^${}()|[\]\\]/g, "\\$&");
  }
  return new RegExp(`${out}$`);
}

const config = JSON.parse(readFileSync(join(ROOT, "biome.json"), "utf8"));
const ignores = (config.files?.includes ?? [])
  .filter((p) => p.startsWith("!"))
  .map((p) => p.slice(1));

const tracked = execFileSync("git", ["ls-files"], {
  cwd: ROOT,
  encoding: "utf8",
  maxBuffer: 64 * 1024 * 1024,
})
  .split("\n")
  .filter((f) => f && LINTED.test(f));

const shadowed = [];
for (const file of tracked) {
  for (const pattern of ignores) {
    // An EXACT path is a deliberate choice — the six hand-written runtime-free scripts under
    // apps/web/public are ignored on purpose, because biome would reformat them. Only a WILDCARD
    // can shadow a file by accident, and that is the whole subject of this check.
    if (!pattern.includes("*")) continue;
    // A pattern ending in a directory-contents suffix cannot match a file outside that directory.
    if (pattern.endsWith("/**")) continue;
    if (globToRegExp(pattern).test(file)) shadowed.push({ file, pattern });
  }
}

if (shadowed.length > 0) {
  console.error(
    `\n${shadowed.length} TRACKED source file(s) are silently excluded from biome by an ignore pattern.\n` +
      "Either rename the file, or narrow the pattern (a trailing /** limits it to directory contents):\n",
  );
  for (const { file, pattern } of shadowed) console.error(`  ${file}\n    ignored by  ${pattern}`);
  console.error("");
  process.exit(1);
}

console.log(
  `lint coverage: ${tracked.length} tracked source files, none shadowed by the ${ignores.length} ignore patterns`,
);

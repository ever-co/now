#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
/**
 * Builds the header search's two scripts and enforces their size budgets — the same construction
 * as `build-live.mjs`: authored with their reasoning in `src/live/`, shipped minified to
 * `public/`, and a budget that FAILS the build rather than printing a warning.
 *
 * Two files, because they are paid for at two different moments:
 *
 *  - `search-boot.js` loads with every page (deferred), so it carries the shell's own kind of
 *    budget: it binds the shortcuts and the search icon, and injects the palette on first
 *    interest. 640 B: it measured 523 B gzipped when it was written, and five-eighths of the
 *    shell's 1 KB is still the right order for a file that does a fraction of the shell's work.
 *  - `search.js` is the palette and the autocomplete, and it NEVER loads with a page — only when a
 *    reader focuses (or points at) the field. 3 KB (2,636 B when written) is an assumed number,
 *    not a spec'd one (as `build-market.mjs` says of its own): it is what a combobox, twelve
 *    commands and a defensive reader of `/v1/search` cost when written plainly, and the build
 *    holds it there so growth is a decision rather than drift.
 */
import { gzipSync } from "node:zlib";
import { build } from "esbuild";

const HERE = dirname(fileURLToPath(import.meta.url));

const ENTRIES = [
  {
    src: "search-boot.js",
    who: "every page, deferred — the header search's shortcuts",
    budget: 640,
  },
  {
    src: "search.js",
    who: "a reader who focuses the header search, never on page load",
    budget: 3072,
  },
];

let over = 0;

for (const entry of ENTRIES) {
  const SRC = join(HERE, "..", "src", "live", entry.src);
  const OUT = join(HERE, "..", "public", entry.src);

  const result = await build({
    entryPoints: [SRC],
    outfile: OUT,
    bundle: false,
    minify: true,
    // The same floor as the live scripts: every browser this targets has `fetch`,
    // `AbortController` and optional chaining, and down-levelling only adds bytes.
    target: "es2020",
    format: "iife",
    legalComments: "none",
    write: false,
  });

  const [file] = result.outputFiles;
  mkdirSync(dirname(OUT), { recursive: true });
  writeFileSync(OUT, file.contents);

  const raw = file.contents.length;
  const gz = gzipSync(Buffer.from(file.contents), { level: 9 }).length;
  const source = readFileSync(SRC).length;
  const pct = Math.round((gz / entry.budget) * 100);
  console.log(
    `${entry.src.padEnd(15)} source ${source} B → ${raw} B raw → ${gz} B gzipped  (${pct}% of budget)`,
  );

  if (gz > entry.budget) {
    console.error(
      `\n✗ ${entry.src} is ${gz - entry.budget} B over its ${entry.budget} B gzipped budget.\n` +
        `  It is served to ${entry.who}.\n` +
        "  Budget it deliberately if it must grow; do not nudge this number.",
    );
    over += 1;
  }
}

if (over > 0) process.exit(1);

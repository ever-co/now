#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
/**
 * Builds the claim widget's rank-preview client and enforces its size budget — the third of the
 * plain-file scripts, on the same terms as `build-live.mjs` and `build-market.mjs`: the artefact
 * that ships is what gets measured, and going over fails the build rather than printing a warning.
 *
 * **1 KB gzipped is a deliberately tight assumption, not a spec'd number.** This file drives ONE
 * control on ONE page — an amount box, a select, and five nodes to write into. The patcher gets
 * 2 KB for the whole site's liveness and the market client 4 KB for a money form; a debounced
 * quote that needed more than half the patcher's budget would have stopped being a quote and
 * become an application. When a spec budgets it, that figure replaces this constant.
 */
import { gzipSync } from "node:zlib";
import { build } from "esbuild";

const HERE = dirname(fileURLToPath(import.meta.url));
const SRC = join(HERE, "..", "src", "live", "claim-quote.js");
const OUT = join(HERE, "..", "public", "claim-quote.js");

/** Assumed pending a spec — see the header. Gzipped, because that is what crosses the wire. */
const BUDGET_BYTES = 1024;

const result = await build({
  entryPoints: [SRC],
  outfile: OUT,
  bundle: false,
  minify: true,
  // Same reasoning as its two siblings: every browser that can run this has arrow functions and
  // `const`, so down-levelling would add bytes for browsers that cannot use the file at all.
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

const pct = Math.round((gz / BUDGET_BYTES) * 100);
console.log(
  `claim-quote.js  source ${source} B → ${raw} B raw → ${gz} B gzipped  (${pct}% of budget)`,
);

if (gz > BUDGET_BYTES) {
  console.error(
    `\n✗ the claim-quote client is ${gz - BUDGET_BYTES} B over its ${BUDGET_BYTES} B gzipped budget.\n` +
      "  It drives one control on one page. If it needs to be bigger, budget it deliberately (and\n" +
      "  spec it), do not nudge this number.",
  );
  process.exit(1);
}

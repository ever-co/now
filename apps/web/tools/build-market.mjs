#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
/**
 * Builds the market client and enforces its size budget — the market page's counterpart of
 * `build-live.mjs`, and the same philosophy: the artefact that ships is measured, and going over
 * fails the build rather than printing a warning.
 *
 * The budget is larger than the board patcher's 2 KB because this file carries a second job the
 * patcher refuses on principle: the bid form (validation, the idempotency-key lifecycle, outcome
 * rendering). It is still an order of magnitude under the ~30 KB framework runtime the page would
 * otherwise ship, which is the comparison that justifies its existence.
 *
 * **4 KB gzipped is an assumed number, not a spec'd one.** Spec 001 NFR-1 budgets the patcher;
 * no spec yet budgets this file. When one does, that figure replaces this constant — until then
 * the build enforces the assumption so growth is a decision rather than drift.
 */
import { gzipSync } from "node:zlib";
import { build } from "esbuild";

const HERE = dirname(fileURLToPath(import.meta.url));
const SRC = join(HERE, "..", "src", "live", "market.js");
const OUT = join(HERE, "..", "public", "market.js");

/** Assumed pending a spec — see the header. Gzipped, because that is what crosses the wire. */
const BUDGET_BYTES = 4096;

const result = await build({
  entryPoints: [SRC],
  outfile: OUT,
  bundle: false,
  minify: true,
  // Same reasoning as the patcher: every browser with `EventSource` and `fetch` has arrow
  // functions and `const`; down-levelling adds bytes for browsers that cannot run the file anyway.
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
console.log(`market.js  source ${source} B → ${raw} B raw → ${gz} B gzipped  (${pct}% of budget)`);

if (gz > BUDGET_BYTES) {
  console.error(
    `\n✗ the market client is ${gz - BUDGET_BYTES} B over its ${BUDGET_BYTES} B gzipped budget.\n` +
      "  It exists to be smaller than the runtime it replaces. If it needs to be bigger, budget it\n" +
      "  deliberately (and spec it), do not nudge this number.",
  );
  process.exit(1);
}

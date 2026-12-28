#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
/**
 * Builds the checkout client and enforces its size budget — the payment pages' counterpart of
 * `build-market.mjs`, with the same philosophy: the artefact that ships is measured, and going
 * over fails the build rather than printing a warning nobody reads.
 *
 * ## Its own budget, and why it is not the live patcher's
 *
 * `live.js` is budgeted at 2 KB by spec 001 NFR-1 because it loads on **every** page, including
 * the ones a crawler measures. This file loads on four, all of which a visitor reaches only by
 * deciding to spend money, and it carries work none of the others do: a fetch protocol with an
 * idempotency-key lifecycle, the Stripe.js loader, the Payment Element's mount and its readiness
 * timeout, three fallback triggers, and a poller with a sentence for every state a checkout can
 * be in. Holding it to the patcher's number would buy a smaller file by deleting states the flow
 * really has, and an unstated state is one the buyer is left to guess at.
 *
 * **6 KB gzipped is an assumed number, not a spec'd one** — the figure the checkout design doc
 * (§10.3) wrote down before the code existed, kept here so it is enforced rather than remembered.
 * When a spec budgets this file, that figure replaces this constant. Until then the build makes
 * growth a decision instead of a drift.
 *
 * For scale: the framework runtime these pages omit is ~30 KB, and omitting it is also what lets
 * their Content-Security-Policy be written without `'unsafe-inline'` (design §10.4).
 */
import { gzipSync } from "node:zlib";
import { build } from "esbuild";

const HERE = dirname(fileURLToPath(import.meta.url));
const SRC = join(HERE, "..", "src", "live", "checkout.js");
const OUT = join(HERE, "..", "public", "checkout.js");

/** Assumed pending a spec — see the header. Gzipped, because that is what crosses the wire. */
const BUDGET_BYTES = 6144;

const result = await build({
  entryPoints: [SRC],
  outfile: OUT,
  bundle: false,
  minify: true,
  // Same reasoning as the patcher and the market client: every browser that can run Stripe.js has
  // arrow functions and `const`, so down-levelling would add bytes for browsers that cannot use
  // this page at all.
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
  `checkout.js  source ${source} B → ${raw} B raw → ${gz} B gzipped  (${pct}% of budget)`,
);

if (gz > BUDGET_BYTES) {
  console.error(
    `\n✗ the checkout client is ${gz - BUDGET_BYTES} B over its ${BUDGET_BYTES} B gzipped budget.\n` +
      "  It exists to be smaller than the runtime it replaces, and to keep the payment pages\n" +
      "  free of a framework so their CSP needs no 'unsafe-inline'. If it needs to be bigger,\n" +
      "  budget it deliberately (and spec it), do not nudge this number.",
  );
  process.exit(1);
}

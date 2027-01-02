#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
/**
 * Builds the live scripts and enforces their size budget.
 *
 * Each is authored with its reasoning intact in `src/live/` and shipped minified to `public/`.
 * Those are two different artefacts on purpose: comments explaining why a rule exists are worth
 * their bytes in the repository and worth none of them in a browser.
 *
 * **The budget is enforced here rather than reported.** Spec 001 NFR-1 gives the live layer 2 KB
 * gzipped, on the grounds that a patcher growing toward the runtime it replaced has failed its
 * purpose. A budget nothing checks is a wish, so going over fails the build.
 *
 * ## Why the budget is PER BUNDLE, and why there is more than one bundle
 *
 * NFR-1's 2 KB is really a budget per VISITOR: what matters is the bytes a reader downloads to
 * make the page they asked for live, not the total this repository ships. Boards and the `/about`
 * counter strip are disjoint surfaces — `/` and `/tag/{slug}` have boards and no strip, `/about`
 * has a strip and no board — so a single file carrying both charged every reader for a feature
 * their page cannot show. When the front page gained two boards, a claim widget and an activity
 * feed, that union reached 2327 B and broke the budget outright.
 *
 * Splitting along the seam the pages already draw honours NFR-1 rather than amending it: every
 * page now downloads LESS than it did before. So each entry gets the FULL budget and is checked
 * on its own — a page never loads two of them. Summing them instead would re-impose the very
 * cost-per-visitor error the split removes.
 */
import { gzipSync } from "node:zlib";
import { build } from "esbuild";

const HERE = dirname(fileURLToPath(import.meta.url));
const src = (name) => join(HERE, "..", "src", "live", name);
const out = (name) => join(HERE, "..", "public", name);

/** Spec 001, NFR-1. Gzipped, because that is what crosses the wire. Per bundle — see above. */
const BUDGET_BYTES = 2048;

/**
 * One entry per page-shape. `who` names the pages that load it, so a failure says which readers
 * would have paid for the overage rather than only naming a file.
 */
const ENTRIES = [
  // 2,304 B, not the default 2,048: this one bundle is raised (recorded
  // under NFR-1 in `.specify/specs/001-static-routes-ship-no-hydration/spec.md`) so the front
  // page's "earned today" counter could stay live (D114) without a second script on the page.
  {
    src: "patcher.js",
    out: "live.js",
    who: "/ and /tag/{slug} — the boards and the feed",
    budget: 2304,
  },
  { src: "counters.js", out: "counters.js", who: "/about — the counter strip" },
  { src: "hire.js", out: "hire.js", who: "/hire, the list of everyone for hire", budget: 1024 },
  // The frame's controls on every page: the theme, the menu drawer, fetching the app launcher.
  // Every page loads it, so it carries its own, smaller budget: half the patcher's, because a
  // frame that needed more script than the live board it frames would have its priorities inverted.
  { src: "shell.js", out: "shell.js", who: "every page, the frame", budget: 1024 },
  // The app's frame (ruling D128): the sidebar's collapse and Ever SI, conversation included. A
  // signed-in page only, so no signed-out reader pays a byte of it.
  {
    src: "app-shell.js",
    out: "app-shell.js",
    who: "a signed-in page, the app frame",
    budget: 3072,
  },
  // The prompt at the top of a page: keeps the words and leads to where they are answered.
  { src: "ask.js", out: "ask.js", who: "/ and /sell, the prompt", budget: 640 },
  // The table of contents' position mark (ruling 3). Its own entry rather than a branch inside
  // shell.js: the pages that HAVE a table of contents are the handful of long reads, and every
  // board would have paid for a file that finds nothing.
  {
    src: "toc.js",
    out: "toc.js",
    who: "the long reads, the table of contents",
    budget: 1024,
  },
  // The share panel's copy button, on seller pages only. Half again of the table of contents'
  // budget: the panel is four affordances and three of them are markup, so the only thing this
  // file may ever grow into is a second button — and if it needs more than that, the panel has
  // started doing something a reader did not ask a seller page to do.
  {
    src: "share.js",
    out: "share.js",
    who: "a seller page — the share panel's copy button",
    budget: 512,
  },
];

let over = 0;

for (const entry of ENTRIES) {
  const SRC = src(entry.src);
  const OUT = out(entry.out);

  const result = await build({
    entryPoints: [SRC],
    outfile: OUT,
    bundle: false,
    minify: true,
    // No transpilation down-level: these only ever run in a browser that has `EventSource`, and
    // every one of those has arrow functions and `const`. Down-levelling would add bytes to
    // support browsers that cannot use the file at all.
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
  const budget = entry.budget ?? BUDGET_BYTES;
  const pct = Math.round((gz / budget) * 100);

  console.log(
    `${entry.out.padEnd(11)} source ${source} B → ${raw} B raw → ${gz} B gzipped  (${pct}% of budget)`,
  );

  if (gz > budget) {
    console.error(
      `\n✗ ${entry.out} is ${gz - budget} B over its ${budget} B gzipped budget.\n` +
        `  It is served to ${entry.who}.\n` +
        "  It exists to be smaller than the runtime it replaces. If it needs to be bigger, that is a\n" +
        "  spec change (001 NFR-1), not a number to nudge — and splitting a page-specific feature\n" +
        "  into its own entry above is the move that keeps the budget honest.",
    );
    over += 1;
  }
}

if (over > 0) process.exit(1);

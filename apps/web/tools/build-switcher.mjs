#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Bundles the Ever app launcher (`src/live/switcher.js` with `@ever-co/ui`'s switcher, rail and
 * catalog) into `public/switcher.js` and `public/switcher.css`.
 *
 * Its own tool rather than an entry of `build-live.mjs`: those files are ours, ship as written and
 * are measured in hundreds of bytes on the page-load path; this one is a package's component,
 * bundled, and never on that path. `shell.js` fetches both files at the first sign of a person on
 * the page. The budget is a tripwire for the package growing, 15% over what 0.2.3
 * measures.
 */
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { gzipSync } from "node:zlib";
import { build } from "esbuild";

const WEB = join(dirname(fileURLToPath(import.meta.url)), "..");
const BUDGET = { "switcher.js": 21504, "switcher.css": 4608 };

const result = await build({
  stdin: {
    contents:
      'import "@ever-co/ui/styles.css"; import "@ever-co/ui/app-switcher/rail.css"; import "./src/live/switcher.js";',
    resolveDir: WEB,
    sourcefile: "switcher-entry.js",
  },
  outfile: join(WEB, "public", "switcher.js"),
  bundle: true,
  minify: true,
  target: "es2020",
  format: "iife",
  legalComments: "none",
  // One line naming what is inside, since a minified bundle has lost every header it had.
  banner: {
    js: "/*! @ever-co/ui, Copyright (c) Ever Co. LTD, Apache-2.0 AND LicenseRef-Ever-Brand */",
  },
  write: false,
});

let over = 0;
mkdirSync(join(WEB, "public"), { recursive: true });
for (const file of result.outputFiles) {
  const name = file.path.replaceAll("\\", "/").split("/").pop();
  writeFileSync(file.path, file.contents);
  const gz = gzipSync(Buffer.from(file.contents), { level: 9 }).length;
  const budget = BUDGET[name];
  console.log(
    `${name.padEnd(13)} ${file.contents.length} B raw → ${gz} B gzipped  (budget ${budget} B)`,
  );
  if (gz > budget) {
    console.error(`\n✗ ${name} is ${gz - budget} B over its budget. Did @ever-co/ui grow?`);
    over += 1;
  }
}
if (over > 0) process.exit(1);

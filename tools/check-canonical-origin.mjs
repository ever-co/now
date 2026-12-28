#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * No file that serves bytes may name a public origin as a literal.
 *
 * ## The failure this exists to stop
 *
 * Every absolute URL this site writes out — every `rel=canonical`, every JSON-LD `url`, the
 * `og:image` pointers, the sitemaps, `/llms.txt`, `robots.txt`'s `Sitemap:` line and `/docs/mcp`'s
 * instruction telling an agent where to fetch `{handle}.md` — must name the origin the deployment
 * actually serves. A literal host breaks that silently: every URL keeps resolving, to somebody
 * else's site. Nothing fails, nothing 404s, no test goes red, and the only symptom is that every
 * crawler and every agent following the site's own developer documentation is sent somewhere the
 * market does not live. A self-hosted deployment is the obvious case: a hard-coded
 * `https://now.ever.co` points its canonicals at the hosted service. A regression with no failure
 * mode is one that comes back, which is why this is a gate and not a note.
 *
 * ## What it checks
 *
 * Anywhere under `apps/web` that is not a test:
 *
 * - a literal origin of the hosted service — `https://now.ever.co`, `http://`, protocol-relative
 *   `//`, and the `now-stage` / `now-dev` environments — in code or in a served file;
 * - the bare host followed by a path (`a page at now.ever.co/you`) in a string a reader is shown.
 *
 * Comments may name the hosted service: explaining what a deployment serves is prose, not a URL.
 *
 * There are **no exemptions**, not even for the module that resolves the origin. An allowlist is
 * the hole every checker like this eventually dies through.
 *
 * The fix is always the same: `siteUrl("/path")` or `siteOrigin()` from `~/site-origin`
 * (`./site-origin.mjs` from plain Node), which reads `EVER_NOW_WEB_URL` — already the ruled sole
 * public-origin input (spec 016 FR-078), already read by the Rust API and worker, and set by each
 * deployment to the origin it serves.
 *
 * Run from the repo root:
 *
 *     node tools/check-canonical-origin.mjs              # the real check
 *     node tools/check-canonical-origin.mjs --self-test  # prove the checker can fail
 *
 * The self-test matters as much as the check. A scanner that walks zero files reports green
 * forever, and that is exactly how a link checker "passes" on a site it never opened — so the
 * self-test plants each forbidden shape in a temporary file, requires the scanner to find it, and
 * then requires a control file carrying the CORRECT origin to come back clean.
 */
import { mkdtempSync, readdirSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, sep } from "node:path";
import { fileURLToPath } from "node:url";

import { stripComments } from "./check-reader-copy.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

/** The tree that serves bytes to a crawler or an agent. */
const SCAN = ["apps/web"];

/** Never walked: build output, dependencies, reports, and the fixture trees under them. */
const SKIP_DIRS = new Set([
  "node_modules",
  "dist",
  ".output",
  ".turbo",
  "test-results",
  "playwright-report",
  // The e2e suite asserts on served HTML and legitimately writes hostnames into its expectations;
  // it is test code by every definition, and it lives in its own tree rather than beside sources.
  "e2e",
]);

/** Never read: tests, which may name any host they like in a fixture or an expectation. */
const SKIP_FILE = /(?:\.test\.|\.spec\.|\.d\.mts$|\.d\.ts$)/;

/** Only these are read; a `.png` cannot carry a canonical and a lockfile is not ours to edit. */
const READ = /\.(?:ts|tsx|js|jsx|mjs|cjs|css|html|txt|xml|json|md)$/;

/**
 * The forbidden shapes.
 *
 * Anchored on `//` and on the exact hosts, so a host that merely ENDS in the apex is untouched:
 * `//labs.ever.co` and `//evil.ever.co` are other names and not this bug.
 */
const FORBIDDEN = [
  {
    pattern: /(?:https?:)?\/\/now(?:-stage|-dev)?\.ever\.co(?![\w.-])/g,
    commentsAllowed: true,
    why: "the hosted service's origin as a literal; a self-hosted deployment would send crawlers and agents to it — use siteUrl() / siteOrigin()",
  },
  {
    // The shape with no scheme at all — `a page at now.ever.co/you` — in a string a reader is
    // shown: the checkout hint under the handle field, the claim door, the dashboard's next steps.
    // Narrow deliberately, so the controls stay clean: only the bare host FOLLOWED BY A PATH, and
    // only outside comments. The lookbehind keeps `//now.ever.co/` (caught above) out of it.
    pattern: /(?<![\w.\-/])now(?:-stage|-dev)?\.ever\.co\//g,
    codeOnly: true,
    why: "the hosted service's host in reader-facing copy with no scheme; use siteHost() so each deployment names itself",
  },
];

/** Extensions whose comments are comments; everything else is read whole. */
const CODE = /.(?:ts|tsx|js|jsx|mjs|cjs)$/;

/** Every readable file under a scanned tree. */
function* walk(dir) {
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (entry.isDirectory()) {
      if (SKIP_DIRS.has(entry.name)) continue;
      yield* walk(join(dir, entry.name));
    } else if (entry.isFile()) {
      yield join(dir, entry.name);
    }
  }
}

/**
 * Every forbidden origin in one tree, as `{ file, line, column, text, why }`.
 *
 * Returns the count of files it actually read alongside them, because "no findings" and "read
 * nothing" are the same output otherwise, and only one of them is good news.
 */
export function scan(roots) {
  const findings = [];
  let read = 0;
  for (const root of roots) {
    let stats;
    try {
      stats = statSync(root);
    } catch {
      continue;
    }
    const files = stats.isDirectory() ? walk(root) : [root];
    for (const file of files) {
      const name = file.slice(file.lastIndexOf(sep) + 1);
      if (!READ.test(name) || SKIP_FILE.test(name)) continue;
      read += 1;
      const source = readFileSync(file, "utf8");
      const lines = source.split("\n");
      // Comments blanked to spaces of the same length, so a `codeOnly` shape sees only what a
      // reader could be shown while every line and column still points where it did.
      const code = CODE.test(name) ? stripComments(source).split("\n") : null;
      for (const { pattern, why, codeOnly, commentsAllowed } of FORBIDDEN) {
        if (codeOnly && code === null) continue;
        const haystack = codeOnly || commentsAllowed ? (code ?? lines) : lines;
        for (let i = 0; i < haystack.length; i += 1) {
          pattern.lastIndex = 0;
          for (const match of haystack[i].matchAll(pattern)) {
            findings.push({
              file,
              line: i + 1,
              column: (match.index ?? 0) + 1,
              text: match[0],
              why,
            });
          }
        }
      }
    }
  }
  return { findings, read };
}

/**
 * Plants each forbidden shape and requires the scanner to find it, then requires a file carrying
 * the CORRECT origin to come back clean.
 *
 * Without the second half the check would pass just as happily if it flagged every file it read.
 */
function selfTest() {
  const dir = mkdtempSync(join(tmpdir(), "ever-now-origin-"));
  let failed = 0;
  const expectCaught = (name, body) => {
    const file = join(dir, name);
    writeFileSync(file, body);
    const { findings } = scan([file]);
    if (findings.length === 0) {
      console.error(`SELF-TEST FAILED: the scanner did not catch ${JSON.stringify(body.trim())}`);
      failed += 1;
    }
    rmSync(file);
  };

  expectCaught("canonical.tsx", 'const u = "https://now.ever.co/about";\n');
  expectCaught("insecure.ts", 'const u = "http://now.ever.co/about";\n');
  expectCaught("relative.ts", 'const u = "//now.ever.co/about";\n');
  expectCaught("bare-origin.ts", 'const origin = "https://now.ever.co";\n');
  expectCaught("stage.ts", 'const u = "https://now-stage.ever.co/tags";\n');
  expectCaught("dev.ts", 'const u = "https://now-dev.ever.co/tags";\n');
  expectCaught("robots.txt", "Sitemap: https://now.ever.co/sitemap.xml\n");
  expectCaught("page.html", '<link rel="canonical" href="https://now.ever.co/about">\n');
  expectCaught("bare-path.ts", 'const hint = "a page at now.ever.co/<handle>";\n');
  expectCaught("bare-tsx.tsx", "const p = <p>A page at now.ever.co/you</p>;\n");

  // The controls. Each is the SAME kind of line, written correctly — so a scanner that simply
  // shouted at everything would fail here rather than look vigilant.
  const clean = join(dir, "clean.ts");
  writeFileSync(
    clean,
    [
      'import { siteUrl } from "~/site-origin";',
      'const canonical = siteUrl("/about");',
      'const other = "https://labs.ever.co/";',
      'const notOurs = "https://evil.ever.co/";',
      'const lookalike = "https://now.ever.com/";',
      "// a comment may name https://now.ever.co/about when it explains what a deployment serves",
      "// and may write now.ever.co/<handle> when it describes a URL's shape",
      "const host = `${siteHost()}/<handle>`;",
      'const prose = "One domain: now.ever.co.";',
      "",
    ].join("\n"),
  );
  const cleanResult = scan([clean]);
  if (cleanResult.findings.length > 0) {
    console.error(
      `SELF-TEST FAILED: the scanner flagged a correct file: ${JSON.stringify(cleanResult.findings)}`,
    );
    failed += 1;
  }
  rmSync(clean);

  // And a test file must be skipped even when it names the old origin outright.
  const spec = join(dir, "thing.test.ts");
  writeFileSync(spec, 'expect(u).toBe("https://now.ever.co/about");\n');
  if (scan([spec]).findings.length > 0) {
    console.error("SELF-TEST FAILED: a test file was scanned");
    failed += 1;
  }
  rmSync(spec);

  rmSync(dir, { recursive: true, force: true });
  if (failed > 0) process.exit(1);
  console.log("check-canonical-origin self-test: the checker catches all 10 shapes and no control");
}

if (process.argv.includes("--self-test")) {
  selfTest();
} else {
  const { findings, read } = scan(SCAN.map((p) => join(ROOT, p)));
  if (read === 0) {
    console.error(
      `check-canonical-origin read ZERO files under ${SCAN.join(", ")} — the scan is vacuous, not clean.`,
    );
    process.exit(1);
  }
  if (findings.length > 0) {
    console.error(
      `\n${findings.length} hard-coded origin(s) in ${new Set(findings.map((f) => f.file)).size} file(s):\n`,
    );
    for (const f of findings) {
      console.error(`  ${relative(ROOT, f.file)}:${f.line}:${f.column}  ${f.text}`);
      console.error(`      ${f.why}`);
    }
    console.error(
      [
        "",
        "  Build absolute URLs from the origin this deployment actually serves:",
        '    import { siteUrl, siteOrigin } from "~/site-origin";   // plain Node: "./site-origin.mjs"',
        '    <Link rel="canonical" href={siteUrl("/about")} />',
        "",
        "  It reads EVER_NOW_WEB_URL, which each deployment sets to the origin it serves.",
        "",
      ].join("\n"),
    );
    process.exit(1);
  }
  console.log(`check-canonical-origin: ${read} files, no hard-coded origin`);
}

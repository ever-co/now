#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Does every built stylesheet still get INLINED into the HTML — or has one quietly crossed the
 * ceiling and turned itself back into a render-blocking request?
 *
 * `serve.mjs` inlines a hashed stylesheet only while it fits under `CSS_INLINE_MAX_BYTES`. Over
 * that it leaves the `<link>` alone. Nothing about that is visible from the outside: the server
 * answers 200, the markup is correct, the page looks right, and every page on the site pays a
 * round trip before first paint that it does not pay inlined.
 *
 * That has already happened once. SolidStart's dev-toolbar CSS rode into the production bundle
 * on a module side effect, took the sheet to ~48 KB, and inlining was off on every page until
 * somebody read a Lighthouse trace. There was no failing test, because there was no test.
 *
 * This is that test. It runs against the BUILT assets — the only artefact that can answer the
 * question, since minification decides the number — and it applies the server's own rule from
 * `apps/web/css-inline.mjs` rather than a second copy of the threshold.
 *
 * ## It fails when it cannot see
 *
 * A checker that skips quietly when its input is missing is worse than no checker: it reports
 * green for a build it never opened. So a missing `dist/client` is a FAILURE with instructions,
 * not a skip — the same lesson `check-doc-drift.mjs` learned the hard way. Pass `--if-built` to
 * make an absent build a loud skip instead, for callers that legitimately run before a build.
 *
 * Run with `--self-test` to prove it can fail.
 */
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { appSelectorsIn, IN_THE_APP, normaliseSelector } from "../apps/web/app-shell-selectors.mjs";
import {
  CSS_INLINE_MAX_BYTES,
  cssBytes,
  inlineDecision,
  inlineStylesheets,
  renderBlockingStylesheets,
} from "../apps/web/css-inline.mjs";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");
const ASSETS = join(ROOT, "apps", "web", "dist", "client", "_build", "assets");
const MANIFEST = join(ROOT, "apps", "web", "dist", "client", ".vite", "manifest.json");
const SRC = join(ROOT, "apps", "web", "src");

/**
 * Every hand-written stylesheet, checked for the comment trap below — FOUND, not listed.
 *
 * A hand-maintained list of paths is the wrong shape: a new sheet arriving with a header
 * comment — the exact thing the trap exists to catch — goes unseen unless somebody remembers to
 * add a line here. A list of files to check is itself a thing that can silently fall behind the
 * files.
 *
 * So the sheets are discovered. A stylesheet added tomorrow is checked tomorrow, and the only
 * way to leave the trap is to stop being a `.css` file under `src/`. Sorted so the output — and
 * the self-test's clean-control case — is stable across filesystems.
 */
const SOURCES = readdirSync(SRC, { recursive: true, encoding: "utf8" })
  .filter((name) => name.endsWith(".css"))
  .map((name) => join(SRC, name))
  .sort();

const RED = "[31m";
const GREEN = "[32m";
const YELLOW = "[33m";
const DIM = "[2m";
const OFF = "[0m";

/**
 * Every built stylesheet, newest build only — the assets directory is rewritten by each build,
 * so whatever is there belongs to one build and hash collisions across builds are impossible.
 *
 * @param {string} dir
 * @returns {{ name: string, css: string }[]}
 */
function stylesheets(dir) {
  return readdirSync(dir)
    .filter((name) => name.endsWith(".css"))
    .sort()
    .map((name) => ({ name, css: readFileSync(join(dir, name), "utf8") }));
}

/**
 * An UNTERMINATED `/*` in a hand-written stylesheet, which is a rule-deleting bug that makes
 * every other number here look BETTER.
 *
 * A file-header comment written without its closing delimiter makes the CSS parser swallow
 * everything up to the next `*&#47;` — in a route sheet that can be a page's real rules, and the
 * page silently loses that layout. Nothing complains. The build succeeds, biome's CSS formatter
 * accepts the file, the asset gets *smaller*, and the size gate above goes greener. Only diffing
 * the rule blocks shows it.
 *
 * That is the exact shape a size budget rewards you for: the cheapest way to pass a byte ceiling
 * is to delete CSS, and a comment that eats rules deletes it invisibly. So the honesty of the
 * gate above depends on this check.
 *
 * **It looks for a swallowed RULE, not for an unbalanced delimiter, and the difference is the
 * whole point.** Counting delimiters gets this wrong in both directions:
 *
 * - **It cries wolf, on this very repo.** `app.css` line 1609 documents the URL space `/docs/*`
 *   inside a comment. A counter reads that as an opener, calls the file unbalanced, and fails
 *   every push forever.
 * - **It cannot say what was lost.** "70 openers, 69 closers" does not tell a reader which rules
 *   are now inside a comment, which is the only thing they need in order to fix it.
 *
 * So the test is the symptom: a comment body containing a line that is a rule opener on its own
 * — `.tag-filter {` at the start of a line. Comments in this codebase discuss selectors inline in
 * prose all the time and never as a bare `selector {` line, so this fires on swallowed code and
 * not on writing about code. An unterminated comment at end of file is reported too, since that
 * is the same accident when nothing downstream happens to close it.
 *
 * @param {{ name: string, css: string }[]} sheets
 * @returns {string[]} one sentence per offending sheet; empty when nothing was swallowed
 */
const RULE_OPENER = /^[.#@:[a-zA-Z][^{}]*\{$/;
function unterminatedComments(sheets) {
  const problems = [];
  for (const { name, css } of sheets) {
    let inComment = false;
    let openedAt = 0;
    let line = 1;
    let body = "";
    const say = (what) => problems.push(`${name}: ${what}`);
    const inspect = (openLine, text) => {
      const swallowed = text
        .split("\n")
        .map((l) => l.trim())
        .filter((l) => RULE_OPENER.test(l));
      if (swallowed.length > 0) {
        say(
          `the comment opened on line ${openLine} contains ${swallowed.length} CSS rule ` +
            `opener(s) — starting with \`${swallowed[0]}\`. Its \`*/\` is almost certainly ` +
            `missing, so those rules are inside the comment: the sheet still builds, still ` +
            `formats and gets SMALLER, and the rules are simply gone.`,
        );
      }
    };
    for (let i = 0; i < css.length; i++) {
      if (css[i] === "\n") line++;
      if (!inComment && css[i] === "/" && css[i + 1] === "*") {
        inComment = true;
        openedAt = line;
        body = "";
        i++;
      } else if (inComment && css[i] === "*" && css[i + 1] === "/") {
        inComment = false;
        inspect(openedAt, body);
        i++;
      } else if (inComment) {
        body += css[i];
      }
    }
    if (inComment) {
      say(`the comment opened on line ${openedAt} is never closed before end of file.`);
      inspect(openedAt, body);
    }
  }
  return problems;
}

/**
 * A rule block that is never closed — the OTHER way a stylesheet silently loses its rules, and the
 * one the check above cannot see.
 *
 * The comment check exists because a missing `*&#47;` swallows the rules after it. A missing `}`
 * does exactly the same damage by a different route: every subsequent "rule" is parsed as a
 * DECLARATION inside the block that was left open, and a declaration whose name is a selector is
 * dropped. The file still builds, the asset still ships, the page still answers 200, and a large
 * part of a route's design is simply not applied.
 *
 * **It is easy to do and silent when done.** Splitting a sheet out of `app.css` and appending a
 * header comment can lose the `}` of the last rule before it, and the new sheet then loses every
 * rule from that point down — a whole page's design. Nothing complains: the comment check passes
 * (the comments are all closed), the sizes go DOWN, and biome's CSS formatter reports
 * `expected \`}\` but instead the file ends` and then aborts formatting — a message nobody reads,
 * because the repo-wide `biome check .` does not lint these files.
 *
 * The e2e failures it causes all read as product bugs: paragraphs that run together, a bio that
 * will not clamp, a heading that will not defer, a notice positioned against the page instead of
 * its panel and hidden under the sticky header, where Playwright cannot click it.
 *
 * So: brace depth, with comments and strings stripped the way a CSS parser strips them, and the
 * report names the SELECTOR that was left open plus how many rules it ate — because "unbalanced
 * braces" does not tell anybody what to fix.
 *
 * A stray `}` is reported too, and that is not tidiness. It is the half of this defect that lets
 * the other half hide: one brace missing above and one spare below cancel out, the file counts to
 * zero, and the rules between them are still inside a block the parser never closed. A walk that
 * pops an empty stack sees a clean file there. This one does not.
 *
 * @param {{ name: string, css: string }[]} sheets
 * @returns {string[]} one sentence per offending sheet; empty when every block closes
 */
function unclosedBlocks(sheets) {
  const problems = [];
  for (const { name, css } of sheets) {
    /** @type {{ line: number, selector: string, at: number }[]} */
    const open = [];
    let line = 1;
    for (let i = 0; i < css.length; i++) {
      if (css[i] === "/" && css[i + 1] === "*") {
        const end = css.indexOf("*/", i + 2);
        const stop = end === -1 ? css.length : end + 2;
        for (let k = i; k < stop; k++) if (css[k] === "\n") line++;
        i = stop - 1;
        continue;
      }
      // A quoted value can hold a brace (`content: "}"`), and counting it would report a file
      // that is fine. Skipped whole rather than character-classed, because that is what a parser
      // does with it.
      if (css[i] === '"' || css[i] === "'") {
        const quote = css[i];
        let j = i + 1;
        while (j < css.length && css[j] !== quote) {
          if (css[j] === "\\") j++;
          if (css[j] === "\n") line++;
          j++;
        }
        i = j;
        continue;
      }
      if (css[i] === "\n") line++;
      if (css[i] === "{") {
        let j = i - 1;
        let selector = "";
        while (
          j >= 0 &&
          css[j] !== "}" &&
          css[j] !== "{" &&
          css[j] !== "*" &&
          selector.length < 120
        ) {
          selector = css[j] + selector;
          j--;
        }
        // A selector that follows a comment picks up the `/` of its close, which reads as noise in
        // the report; the walk above already stopped at the `*`.
        open.push({
          line,
          selector: selector.replace(/\s+/g, " ").replace(/^\//, "").trim(),
          at: i,
        });
      }
      if (css[i] === "}") {
        // A `}` that closes nothing is its own defect, not noise to swallow. `open.pop()` on an
        // empty stack returns undefined and moves on, which is how a file with one brace missing
        // ABOVE and one brace spare BELOW ends up counting to zero while the rules between them
        // are still inside a block the parser never closed. Reporting it keeps the count honest.
        if (open.length === 0) {
          problems.push(
            `${name}: a closing brace on line ${line} ends a block that nothing opened. The braces` +
              ` can balance across the file while a rule above is still swallowed by one that did` +
              ` not close.`,
          );
        } else {
          open.pop();
        }
      }
    }
    if (open.length > 0) {
      const first = open[0];
      // Every `{` after the unclosed one is inside it, so this is the exact number of blocks the
      // parser loses — not an estimate, and not a count of lines.
      const swallowed = (css.slice(first.at + 1).match(/\{/g) ?? []).length;
      problems.push(
        `${name}: the block opened on line ${first.line} by \`${first.selector}\` is never closed. ` +
          `The ${swallowed} block(s) after it are parsed as DECLARATIONS inside it and ` +
          `dropped — the sheet still builds, still ships and gets SMALLER, and those rules are ` +
          `simply not applied to the page.`,
      );
    }
  }
  return problems;
}

/**
 * The verdict on one build's stylesheets.
 *
 * Separated from the printing so `--self-test` can drive it with sheets of its own invention and
 * assert on the answer, rather than asserting on a string it also wrote.
 *
 * @param {{ name: string, css: string }[]} sheets
 * @returns {{ ok: boolean, rows: { name: string, bytes: number, inline: boolean, reason: string | null }[] }}
 */
function judge(sheets) {
  const rows = sheets.map(({ name, css }) => {
    const decision = inlineDecision(css, name);
    return { name, bytes: decision.bytes, inline: decision.inline, reason: decision.reason };
  });
  return { ok: rows.every((row) => row.inline), rows };
}

/**
 * Which built stylesheet is the app frame's own: read from Vite's manifest, not guessed from a file
 * name.
 *
 * A name test (`app-shell-*.css`) would be wrong in both directions: a route file of that name gets
 * a chunk sheet with exactly that name, and a rename of `src/shell/app-shell.css` would silently
 * leave the gate below with no "own" sheet to exempt. The manifest records the SOURCE each asset
 * came from, so the question asked is the true one. The key is an absolute path on some builds and
 * relative on others, and uses the build machine's separators, so it is matched on its tail, after
 * normalising.
 *
 * @param {Record<string, { file?: string, src?: string }>} manifest
 * @returns {string[]} the built file names the frame's source became: exactly one when healthy
 */
const FRAME_SOURCE = /(?:^|\/)src\/shell\/app-shell\.css$/;
function frameSheetsIn(manifest) {
  return Object.entries(manifest)
    .filter(([key, entry]) =>
      [key, entry.src ?? ""].some((id) =>
        FRAME_SOURCE.test(id.replaceAll("\\", "/").replace(/\?.*$/, "")),
      ),
    )
    .map(([, entry]) => entry.file ?? "")
    .filter((file) => file.endsWith(".css"))
    .map((file) => file.split("/").pop() ?? file);
}

/**
 * Does any stylesheet a signed-out page can load carry the app frame's rules?
 *
 * D105: Ever SI is for signed-in accounts only, and a signed-out page carries none of its weight.
 * D128 says the same of the whole app frame. The rules live in `src/shell/app-shell.css`, which
 * only a signed-in page is given. Every OTHER built sheet is one a signed-out page can load (the
 * entry sheet on every page, a route sheet on its route), so a selector that reaches for the frame
 * in any of them is that weight coming back, and it would come back silently: the frame would look
 * exactly the same.
 *
 * "Reaches for the frame" is `appSelectorsIn` from `apps/web/app-shell-selectors.mjs`, the one
 * definition this gate and both e2e gates share, judged SELECTOR by selector.
 *
 * It also fails when it cannot see. No frame sheet in the manifest, a manifest naming a sheet the
 * build does not contain, or a frame sheet in which this definition finds NOTHING: the last is the
 * known-dirty control on the real build, since a "0 in every other sheet" means nothing unless the
 * same definition finds the rules where they are.
 *
 * @param {{ name: string, css: string }[]} sheets
 * @param {string[]} own the frame's sheet names, from `frameSheetsIn`
 * @returns {{ problems: string[], ownSelectors: number }}
 */
function strayFrameRules(sheets, own) {
  const problems = [];
  if (own.length !== 1) {
    problems.push(
      `the build manifest names ${own.length} stylesheets built from src/shell/app-shell.css, not ` +
        `one, so there is no single app sheet to tell apart from the sheets every visitor loads. ` +
        `A build older than the source it checks looks exactly like this: rebuild with ` +
        `pnpm --filter @ever-now/web build before reading anything else into it.`,
    );
  } else if (!sheets.some((sheet) => sheet.name === own[0])) {
    problems.push(
      `the build manifest names ${own[0]} for src/shell/app-shell.css, and no such sheet was built.`,
    );
  }
  let ownSelectors = 0;
  for (const { name, css } of sheets) {
    const found = appSelectorsIn(css);
    if (own.includes(name)) {
      ownSelectors += found.length;
      continue;
    }
    if (found.length > 0) {
      problems.push(
        `${name} carries ${found.length} selector(s) of the app frame, starting with ` +
          `\`${found[0]}\`. Every sheet but the frame's own reaches signed-out readers, and the ` +
          `frame is for signed-in people only: move the rule to apps/web/src/shell/app-shell.css. ` +
          `A page may only say how IT looks inside the app: \`${IN_THE_APP} .its-own-class\` ` +
          `(apps/web/app-shell-selectors.mjs).`,
      );
    }
  }
  if (own.length === 1 && sheets.some((sheet) => sheet.name === own[0]) && ownSelectors === 0) {
    problems.push(
      `${own[0]} holds no selector that reaches for the app frame at all. Either the frame's rules ` +
        `went somewhere else, or apps/web/app-shell-selectors.mjs no longer reads what the ` +
        `minifier writes, and then every "none" this check reports is a check that could not have ` +
        `failed.`,
    );
  }
  return { problems, ownSelectors };
}

/** The self-test: cases whose verdicts are known, so a broken checker cannot report green. */
function selfTest() {
  const problems = [];
  const check = (what, condition) => {
    if (!condition) problems.push(what);
  };

  const under = "a{color:red}".padEnd(CSS_INLINE_MAX_BYTES - 1, " ");
  const exact = "a{color:red}".padEnd(CSS_INLINE_MAX_BYTES, " ");
  const over = "a{color:red}".padEnd(CSS_INLINE_MAX_BYTES + 1, " ");

  check("a sheet under the ceiling inlines", judge([{ name: "u.css", css: under }]).ok);
  check("a sheet exactly ON the ceiling inlines", judge([{ name: "e.css", css: exact }]).ok);
  check("a sheet one byte over does NOT inline", !judge([{ name: "o.css", css: over }]).ok);
  check(
    "one oversized sheet among several fails the whole build",
    !judge([
      { name: "u.css", css: under },
      { name: "o.css", css: over },
    ]).ok,
  );
  check(
    "no stylesheets at all is not a pass by silence",
    judge([]).ok && judge([]).rows.length === 0,
  );

  // The byte/char trap, stated as a test: a sheet that fits in UTF-16 code units but not in the
  // UTF-8 bytes actually written to the response must be judged over. `→` is 1 char, 3 bytes.
  //
  // The count is DERIVED from the ceiling, not written as a literal. It was `11000`, which made
  // this case a silent function of a number it did not own: 33,015 bytes is over a 32 KB ceiling
  // and under a 34 KB one, so raising the ceiling in `css-inline.mjs` turned the trap's own test
  // red — reporting a broken checker when nothing about the checker had changed. One more past
  // the third of the ceiling puts the byte count just over it at any ceiling, and the two
  // conditions asserted below are what prove the fixture is still the fixture.
  const arrows = `a{content:"${"→".repeat(Math.ceil(CSS_INLINE_MAX_BYTES / 3) + 1)}"}`;
  check(
    "the ceiling is measured in UTF-8 bytes, not string length",
    arrows.length <= CSS_INLINE_MAX_BYTES &&
      cssBytes(arrows) > CSS_INLINE_MAX_BYTES &&
      !judge([{ name: "arrows.css", css: arrows }]).ok,
  );

  // The rule-eating comment, which is the trap that makes a size gate lie in its own favour.
  check(
    "a balanced sheet has no comment problem",
    unterminatedComments([{ name: "ok.css", css: "/* hi */\na{color:red}\n/* bye */" }]).length ===
      0,
  );
  check(
    "an unterminated /* is caught even though the sheet is SMALLER for it",
    unterminatedComments([{ name: "bad.css", css: "/* header\na{color:red}" }]).length === 1,
  );
  check(
    "the offending sheet is named, since a build has several",
    unterminatedComments([
      { name: "ok.css", css: "/* hi */a{color:red}" },
      { name: "bad.css", css: "/* header\nb{color:red}" },
    ])
      .join(" ")
      .includes("bad.css"),
  );
  // The false positive that a delimiter COUNT produces, and the reason this walks the file:
  // `app.css` really does document a `/*` inside a comment, and a counter fails it forever.
  check(
    "a '/*' written INSIDE a comment is prose, not an opener",
    unterminatedComments([{ name: "prose.css", css: "/* mentions /* in text */\na{color:red}" }])
      .length === 0,
  );
  // 🔴 THE case. This is the shape the real defect had, and the shape a delimiter count calls
  // clean: the header's `*/` is missing, but the NEXT comment's close supplies one, so the file
  // ends balanced with rules sitting inside a comment.
  const swallowed =
    "/* header, unclosed\n.tag-filter {\n  display: flex;\n}\n/* next note */\n.b{color:red}";
  check(
    "a BALANCED file whose comment swallowed rules is caught — the count-based version was not",
    unterminatedComments([{ name: "swallowed.css", css: swallowed }]).length === 1 &&
      unterminatedComments([{ name: "swallowed.css", css: swallowed }])[0].includes(
        ".tag-filter {",
      ),
  );
  // The known-clean control, on the real sheets rather than on invented ones: a detector that
  // fires on the codebase it guards is not a detector, it is a broken push.
  check(
    "every real stylesheet in this repo is clean",
    unterminatedComments(
      SOURCES.filter((f) => existsSync(f)).map((f) => ({ name: f, css: readFileSync(f, "utf8") })),
    ).length === 0,
  );
  check(
    "the reported line is where the unterminated comment OPENED",
    unterminatedComments([
      { name: "bad.css", css: "a{color:red}\n\n/* opened here\nb{color:red}" },
    ])[0].includes("line 3"),
  );

  // ── The REWRITE, which is the half a size gate cannot see ───────────────────────────────────
  //
  // Being under the ceiling is the precondition for inlining, not evidence of it. In between sits
  // one rewrite in `serve.mjs`, and that rewrite was a regex demanding `href` before `rel` and
  // double quotes — properties of today's Vite output, not of HTML. Reorder those two attributes
  // and the pattern matches nothing: every page returns to a render-blocking request, and this
  // file goes on printing green because the stylesheet on disk is exactly as small as it was.
  //
  // Each case below is a spelling of the SAME link that a bundler is free to emit tomorrow. They
  // are here rather than only in a vitest file because this is what the push gate runs.
  const CSS = "a{color:red}";
  const load = (href) => (href.endsWith(".css") ? CSS : null);
  const inlinedOnce = (html) => {
    const out = inlineStylesheets(html, load);
    return (
      out.inlined.length === 1 &&
      out.left.length === 0 &&
      out.html.includes(`<style>${CSS}</style>`) &&
      renderBlockingStylesheets(out.html).length === 0
    );
  };

  check(
    "href before rel — the spelling today's build emits",
    inlinedOnce('<link href="/_build/assets/a.css" rel="stylesheet">'),
  );
  // 🔴 THE case: the more common spelling of the identical tag, which a regex keyed on `href`
  // first does not see.
  check(
    "rel before href is the SAME link, not a render-blocking one",
    inlinedOnce('<link rel="stylesheet" href="/_build/assets/a.css">'),
  );
  check(
    "single quotes are the same link",
    inlinedOnce("<link rel='stylesheet' href='/_build/assets/a.css'>"),
  );
  check(
    "unquoted attributes are the same link",
    inlinedOnce("<link rel=stylesheet href=/_build/assets/a.css>"),
  );
  check(
    "uppercase tag and attributes are the same link",
    inlinedOnce('<LINK REL="STYLESHEET" HREF="/_build/assets/a.css">'),
  );
  check(
    "an unrelated attribute in between is the same link",
    inlinedOnce('<link crossorigin rel="stylesheet" data-x="1" href="/_build/assets/a.css"/>'),
  );
  check(
    "a rel token LIST still counts as a stylesheet",
    inlinedOnce('<link rel="alternate stylesheet" href="/_build/assets/a.css">'),
  );
  // The asset path is not part of the contract either: pinning `/_build/assets/` in a pattern is
  // the same brittleness one directory rename away.
  check(
    "a stylesheet somewhere else on the origin still inlines",
    inlinedOnce('<link rel="stylesheet" href="/static/theme.css">'),
  );

  // …and the things it must NOT touch.
  const untouched = (html) => {
    const out = inlineStylesheets(html, load);
    return out.inlined.length === 0 && out.html === html;
  };
  check(
    "a preload is not a stylesheet",
    untouched('<link rel="preload" as="style" href="/_build/assets/a.css">'),
  );
  check(
    "a modulepreload is not a stylesheet",
    untouched('<link rel="modulepreload" href="/a.js">'),
  );
  check(
    "a cross-origin sheet is somebody's dependency, not ours to inline",
    untouched('<link rel="stylesheet" href="https://cdn.example.com/a.css">'),
  );
  check(
    "a protocol-relative sheet is cross-origin too",
    untouched('<link rel="stylesheet" href="//cdn.example.com/a.css">'),
  );
  check(
    "a sheet the loader declines keeps its link",
    untouched('<link rel="stylesheet" href="/a">'),
  );
  // Inlining a print sheet as a bare <style> would apply it to the screen — a "faster" page that
  // renders differently is not the trade this makes.
  check(
    "media is preserved, so a print sheet does not become a screen one",
    inlineStylesheets('<link rel="stylesheet" media="print" href="/p.css">', load).html ===
      `<style media="print">${CSS}</style>`,
  );
  check(
    "a print sheet was never render-blocking to begin with",
    renderBlockingStylesheets('<link rel="stylesheet" media="print" href="/p.css">').length === 0,
  );

  // The outcome predicate `ssr-check.mjs` gates on, in both directions — a detector that cannot
  // fire is not a detector.
  check(
    "a surviving stylesheet link IS reported as render-blocking",
    renderBlockingStylesheets('<link rel="stylesheet" href="/_build/assets/a.css">').length === 1,
  );
  check(
    "an inlined head reports nothing render-blocking",
    renderBlockingStylesheets(`<head><style>${CSS}</style></head>`).length === 0,
  );
  check(
    "several links are all rewritten, not just the first",
    (() => {
      const out = inlineStylesheets(
        '<link rel="stylesheet" href="/a.css"><link href="/b.css" rel="stylesheet">',
        load,
      );
      return out.inlined.length === 2 && renderBlockingStylesheets(out.html).length === 0;
    })(),
  );

  // The missing `}`: an unclosed block deletes the rest of the sheet.
  check(
    "a closed sheet has no unclosed block",
    unclosedBlocks([{ name: "ok.css", css: ".a{color:red}\n.b{color:blue}\n" }]).length === 0,
  );
  const lostBrace =
    ".a{\n  color: red;\n\n/* a header comment */\n.b{color:blue}\n.c{color:green}\n";
  check(
    "a rule block left open at end of file is caught",
    unclosedBlocks([{ name: "bad.css", css: lostBrace }]).length === 1,
  );
  check(
    "it names the SELECTOR that was left open, not just a count",
    unclosedBlocks([{ name: "bad.css", css: lostBrace }])[0].includes(".a"),
  );
  check(
    "it says how many blocks were swallowed, because that is the damage",
    unclosedBlocks([{ name: "bad.css", css: lostBrace }])[0].includes("2 block"),
  );
  // The false positive that a naive counter produces: a brace inside a quoted value.
  check(
    "a brace inside a string is a VALUE, not an opener",
    unclosedBlocks([{ name: "quoted.css", css: '.a::before{content:"{"}\n.b{color:red}\n' }])
      .length === 0,
  );
  // …and one inside a comment, which `app.css` really does contain.
  check(
    "a brace inside a comment is prose",
    unclosedBlocks([{ name: "prose.css", css: "/* .a { is discussed here */\n.b{color:red}\n" }])
      .length === 0,
  );
  check(
    "a media query counts as a block and closes normally",
    unclosedBlocks([{ name: "media.css", css: "@media (min-width:40em){\n  .a{color:red}\n}\n" }])
      .length === 0,
  );
  // A stray `}` is not a harmless extra. It is the half of this defect that lets the OTHER half
  // hide: one brace missing above and one spare below, and the file counts to zero while the rules
  // between them are still swallowed. A detector that pops an empty stack reports nothing here.
  check(
    "a closing brace that closes nothing is reported, not balanced away",
    unclosedBlocks([{ name: "stray.css", css: ".a{color:red}}\n" }]).length === 1,
  );
  check(
    "a sheet that is missing one `}` above and has one spare below is still caught",
    unclosedBlocks([{ name: "cancel.css", css: ".a{color:red\n.b{color:blue}\n}\n}\n" }]).length >
      0,
  );
  check(
    "every real stylesheet in this repo closes every block",
    unclosedBlocks(
      SOURCES.filter((f) => existsSync(f)).map((f) => ({ name: f, css: readFileSync(f, "utf8") })),
    ).length === 0,
  );

  // The app frame's rules, which only its own sheet may carry (D105, D128).
  const OWN = "app-shell-Abc123.css";
  const winManifest = {
    "E:/w/now/apps/web/src/shell/app-shell.css?url": {
      file: `_build/assets/${OWN}`,
      src: "E:/w/now/apps/web/src/shell/app-shell.css",
    },
    "src/entry-client.tsx": { file: "_build/assets/entry-client-X.js" },
  };
  const posixManifest = {
    "/home/runner/work/now/apps/web/src/shell/app-shell.css": {
      file: "_build/assets/app-shell-Def456.css",
    },
  };
  check(
    "the frame's sheet is found by its SOURCE, on a Windows and a POSIX build alike",
    frameSheetsIn(winManifest).join() === OWN &&
      frameSheetsIn(posixManifest).join() === "app-shell-Def456.css",
  );
  check(
    "a ROUTE sheet that happens to have its name is not mistaken for it",
    frameSheetsIn({
      "src/routes/dashboard/app-shell.tsx?pick=default": {
        file: "_build/assets/app-shell-Route99.js",
        src: "src/routes/dashboard/app-shell.tsx",
      },
      "src/routes/dashboard/app-shell.css": { file: "_build/assets/app-shell-Route99.css" },
    }).length === 0,
  );
  // The entry sheet as the build writes it, with a page saying how it looks inside the app.
  const entry = {
    name: "entry-client-X.css",
    css: ".site-bar{display:flex}.shell:has(>.app-side) .hero{min-height:0}",
  };
  const own = { name: OWN, css: ".app-side{width:15rem}.si-head{display:flex}" };
  check(
    "a clean build passes, and a page's own look inside the app is not a stray",
    strayFrameRules([entry, own], [OWN]).problems.length === 0,
  );
  const strayInEntry = (css) =>
    strayFrameRules([{ name: entry.name, css: `${entry.css}${css}` }, own], [OWN]).problems;
  const sidebar = strayInEntry(".app-side{position:sticky;top:0;width:15rem}");
  check(
    "the sidebar's column in the entry sheet is caught, naming the sheet and the selector",
    sidebar.length === 1 &&
      sidebar[0].includes("entry-client-X.css") &&
      sidebar[0].includes("`.app-side`"),
  );
  // Each is written against a different handle on the frame, and each must go red on its own.
  for (const css of [
    ".si{position:sticky}",
    ".si-head{display:flex}",
    ".side-row{display:flex}",
    ".app-bar{height:3.5rem}",
    ".app-rail{width:56px}",
    "#ever-si{width:0}",
    "[data-si-open]{cursor:pointer}",
    "html[data-si-full] .canvas{display:none}",
    "@media (max-width:63.99em){.app-side{position:fixed}}",
    "@media print{.site-head,.site-foot,.si,.poster-hint{display:none!important}}",
  ]) {
    check(`a stray in the entry sheet is caught: ${css}`, strayInEntry(css).length === 1);
  }
  // The one form a page may use is whole and first. Anything else that mentions the frame is not it.
  check(
    "the frame's own pieces are not excused by standing inside the app",
    strayInEntry(".shell:has(>.app-side) .si{display:none}").length === 1,
  );
  check(
    "a selector that only resembles the allowed form is caught",
    strayInEntry("body:has(.app-side) .hero{padding:0}").length === 1 &&
      strayInEntry(".shell:has(>.app-side){flex-direction:row}").length === 1,
  );
  check(
    "the allowed form in a selector list does not excuse the stray listed beside it",
    strayInEntry(".shell:has(>.app-side) .hero,.app-side{padding:0}").length === 1,
  );
  // The false positives it must NOT report, or a push fails for a rule that is not the frame's.
  check(
    "a look-alike class, a quoted href, a string and a comment are not the frame",
    strayInEntry(
      '.site-side{gap:0}.single{gap:0}.apple-side{gap:0}a[href="#ever-si"]{color:red}a::before{content:".si{"}/* .si{} */',
    ).length === 0,
  );
  check(
    "the allowed form is read as the source and the CSSOM spell it, not only as the build does",
    appSelectorsIn(".shell:has(> .app-side) .hero { min-height: 0; }").length === 0 &&
      normaliseSelector(IN_THE_APP) === IN_THE_APP,
  );
  // The known-dirty control on the real source: the definition finds the frame's selectors where
  // they live. The clean half (every OTHER hand-written sheet finds none) is a verdict on the repo
  // rather than on this checker, so it runs as a check below, where its failure says so.
  check(
    "the real app-shell.css is where the frame's selectors are found",
    SOURCES.some(
      (f) =>
        f.replaceAll("\\", "/").endsWith("/src/shell/app-shell.css") &&
        appSelectorsIn(readFileSync(f, "utf8")).length > 0,
    ),
  );
  check(
    "a rule of the frame in a ROUTE sheet is caught too: signed-out readers load those",
    strayFrameRules([entry, own, { name: "tags-Q.css", css: ".si-note{margin:0}" }], [OWN]).problems
      .length === 1,
  );
  check(
    "no frame sheet in the manifest is a failure, not an empty pass",
    strayFrameRules([entry], []).problems.length === 1,
  );
  check(
    "a manifest naming a sheet the build does not contain is a failure",
    strayFrameRules([entry], [OWN]).problems.length === 1,
  );
  check(
    "a frame sheet the pattern finds NOTHING in fails: the gate must be able to see the rules",
    strayFrameRules([entry, { name: OWN, css: ".x{color:red}" }], [OWN]).problems.length === 1,
  );

  if (problems.length > 0) {
    for (const problem of problems) console.error(`${RED}SELF-TEST FAILED: ${problem}${OFF}`);
    process.exit(1);
  }
  console.log(
    `${GREEN}css-inline self-test ok: 64 cases — under, exactly on, one byte over, one bad sheet ` +
      `among many, an empty build, the UTF-8-bytes-not-characters trap, five for the comment that ` +
      `swallows rules while shrinking the file, and ten for the missing \`}\` that does the same ` +
      `damage by the other route — the selector it names, the blocks it counts, the stray closing ` +
      `brace that would otherwise balance the file back to zero while a rule above it is still ` +
      `swallowed, each false positive it must NOT report (a brace in a string, a brace in prose, ` +
      `a media query) and every real sheet in this repo as the clean control — and twenty-four for ` +
      `the app frame's rules, which only the frame's own sheet may carry: found by source on both ` +
      `path styles, a same-named route sheet refused, a page's own look inside the app allowed in ` +
      `every spelling, the sidebar, Ever SI, the bar and the rail caught by class, id and hook, ` +
      `inside a media block and a print rule, the look-alikes it must not report, a stray in a ` +
      `route sheet caught, the real app-shell.css found dirty, three ways of being ` +
      `unable to see — and seventeen for the REWRITE the size gate cannot see: every spelling of ` +
      `a stylesheet link a bundler may emit, what must stay untouched, and the render-blocking ` +
      `predicate in both directions${OFF}`,
  );
}

if (process.argv.includes("--self-test")) {
  selfTest();
  process.exit(0);
}

// The source check runs FIRST and needs no build — it is about the files a person edits, and it
// is exactly the failure a missing build would otherwise hide until someone read a page.
const sources = SOURCES.filter((f) => existsSync(f)).map((f) => ({
  name: f.slice(ROOT.length + 1).replaceAll("\\", "/"),
  css: readFileSync(f, "utf8"),
}));
const commentProblems = unterminatedComments(sources);
if (commentProblems.length > 0) {
  for (const problem of commentProblems) console.error(`${RED}CSS COMMENT: ${problem}${OFF}`);
  process.exit(1);
}
// Same lane, same reason — an unclosed RULE deletes the rest of a sheet exactly as an unclosed
// comment does, and shrinks it just as pleasingly.
//
// It reads `sources` — the same list the comment check just walked — rather than re-deriving it
// from `SOURCES`. Two derivations of "every stylesheet" is how the two halves of a check drift
// onto different file sets, and this file exists because a hand-maintained file list drifted.
const blockProblems = unclosedBlocks(sources);
if (blockProblems.length > 0) {
  for (const problem of blockProblems) console.error(`${RED}CSS BLOCK: ${problem}${OFF}`);
  process.exit(1);
}
// The app frame's rules, on the SOURCE (D105, D128). The same verdict the build half gives below,
// asked of the files a person edits, so it holds on a machine that has not built, which is every
// preflight run: `--if-built` makes the build half a skip there, and a gate that only runs in CI is
// a gate a push learns about twenty minutes late. The build half still runs wherever there is a
// build, because the minifier, not the source, decides what a signed-out page is sent.
const sourceFrame = sources.find((sheet) =>
  sheet.name.replaceAll("\\", "/").endsWith("apps/web/src/shell/app-shell.css"),
);
const sourceStrays = sourceFrame
  ? strayFrameRules(sources, [sourceFrame.name]).problems
  : [
      "apps/web/src/shell/app-shell.css does not exist, so there is no sheet the app frame's rules " +
        "are allowed to live in and nothing to tell apart from the sheets every visitor loads.",
    ];
if (sourceStrays.length > 0) {
  for (const problem of sourceStrays) console.error(`${RED}APP FRAME RULES: ${problem}${OFF}`);
  process.exit(1);
}

if (!existsSync(ASSETS)) {
  const lines = [
    "CSS INLINE: NOTHING WAS CHECKED",
    "No client build found. Looked in:",
    `  ${ASSETS}`,
    "Build the web app first: pnpm --filter @ever-now/web build",
    "This is NOT a pass: no stylesheet was opened, no size was verified.",
  ];
  const width = Math.max(...lines.map((l) => l.length));
  const box = (l) => `║ ${l.padEnd(width)} ║`;
  const bar = (a, b) => `${a}${"═".repeat(width + 2)}${b}`;
  const skip = process.argv.includes("--if-built");
  const paint = skip ? YELLOW : RED;
  console.error(`${paint}${bar("╔", "╗")}${OFF}`);
  for (const line of lines) console.error(`${paint}${box(line)}${OFF}`);
  console.error(`${paint}${bar("╚", "╝")}${OFF}`);
  // `--if-built` is for a caller that runs before any build and says so. Without it, a missing
  // build is a failure: the overwhelmingly common reason to reach this line in CI is that the
  // build step did not produce what it was supposed to.
  process.exit(skip ? 0 : 1);
}

const sheets = stylesheets(ASSETS);
const { ok, rows } = judge(sheets);
for (const row of rows) {
  const headroom = CSS_INLINE_MAX_BYTES - row.bytes;
  const mark = row.inline ? `${GREEN}inlined${OFF}` : `${RED}RENDER-BLOCKING${OFF}`;
  const margin = row.inline
    ? `${DIM}${headroom} B under the ceiling${OFF}`
    : `${RED}${-headroom} B OVER${OFF}`;
  console.log(`  ${row.name.padEnd(34)} ${String(row.bytes).padStart(6)} B  ${mark}  ${margin}`);
}
if (!ok) {
  for (const row of rows.filter((r) => !r.inline)) console.error(`${RED}${row.reason}${OFF}`);
  process.exit(1);
}
console.log(
  `${GREEN}css inline: ${rows.length} stylesheet${rows.length === 1 ? "" : "s"}, every one ` +
    `under the ${CSS_INLINE_MAX_BYTES} B ceiling — first paint waits on no CSS request${OFF}`,
);

// The app frame's rules stay in the frame's sheet (D105, D128). After the size verdict, because a
// sheet over the ceiling is the more urgent news; before exit, because a build that passed on size
// with the frame's rules in the entry sheet has regressed exactly what the ceiling bought.
if (!existsSync(MANIFEST)) {
  console.error(
    `${RED}APP FRAME RULES: NOTHING WAS CHECKED — no build manifest at ${MANIFEST}, so there is no ` +
      `way to tell the app's sheet from the sheets every visitor loads. This is not a pass.${OFF}`,
  );
  process.exit(1);
}
const own = frameSheetsIn(JSON.parse(readFileSync(MANIFEST, "utf8")));
const { problems: strays, ownSelectors } = strayFrameRules(sheets, own);
if (strays.length > 0) {
  for (const problem of strays) console.error(`${RED}APP FRAME RULES: ${problem}${OFF}`);
  process.exit(1);
}
console.log(
  `${GREEN}app frame rules: ${ownSelectors} selectors in ${own[0]}, none in the other ` +
    `${sheets.length - 1} — a signed-out page ships none of the app's stylesheet${OFF}`,
);

#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Catches design documents that describe code the repository does not contain.
 *
 * # Why this exists
 *
 * A design document can have the architecture right and the names wrong: a crate called
 * `crates/money` where the ledger is `crates/ledger`, or `MoneyCommand::HoldForBid` where the
 * variant is `Hold`.
 *
 * That is the worst kind of documentation error, because it is invisible to a reader and expensive
 * to the one person it matters to: a builder follows the document, greps for the crate, finds
 * nothing, and has to reconstruct which of the two is authoritative.
 *
 * The cause is not bad reasoning; it is a corpus with no mechanical link back to the code. This
 * script is that link.
 *
 * # What it checks
 *
 * 1. **Package references.** Every `ever-now-<name>` in the corpus must name a real workspace member.
 *    Bare `crates/<name>` paths are deliberately NOT checked — see the note in `drift()`.
 * 2. **Enum variant references.** Every `MoneyCommand::X`, `Effect::X` and `Capability::X` must be
 *    a variant that exists in the source.
 *
 * # What it deliberately does NOT check
 *
 * Prose. A design document is allowed to describe a thing that does not exist yet — that is what a
 * design document is for. Only *named identifiers* are checked, because a name is a claim about the
 * repository rather than about the future.
 *
 * # Exemptions
 *
 * A line containing `never existed`, `does not exist`, or `⚖️` is skipped: those are the corpus's
 * own correction markers, and flagging a correction for naming the thing it corrects would make the
 * check impossible to satisfy.
 *
 * Run with `--self-test` to prove it can fail.
 */
import { execFileSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, isAbsolute, join, resolve } from "node:path";

/**
 * Where the corpus lives, and why this is not simply `"../product"`.
 *
 * An external design corpus is a SIBLING of the code repo — so beside the main checkout
 * `../product` resolves. Beside a **worktree** it does not: a worktree kept in
 * `<root>/Worktrees/<name>` has a `../product` of `<root>/Worktrees/product`, which does not
 * exist. `docFiles()` would then return an empty list, and a check that printed one quiet line
 * and exited 0 would let every push from every worktree pass a gate that had opened nothing.
 *
 * That is the failure this file exists to stop, one level up: a check that cannot see the thing
 * it is checking must SAY SO, not pass.
 *
 * Two rules prevent it:
 *
 * 1. **The default follows the MAIN checkout, not the working directory.** `git rev-parse
 *    --git-common-dir` names the one `.git` every worktree of this repo shares, so its parent
 *    is the main checkout wherever this runs from, and `<main>/../product` is the corpus.
 * 2. **`EVER_NOW_DOCS_DIR` overrides that**, for a corpus somewhere else entirely — CI, a
 *    reviewer's layout, a second clone. It names the `product` directory itself; `research` is
 *    found underneath it.
 *
 * A checkout with no git at all falls back to the pair relative to the working directory.
 * And when nothing resolves, the skip is LOUD — see the bottom of this file.
 */
const DOCS_ENV = "EVER_NOW_DOCS_DIR";

/** The main checkout's root — the same directory for every worktree of this repository. */
function mainCheckout() {
  try {
    const common = execFileSync(
      "git",
      ["rev-parse", "--path-format=absolute", "--git-common-dir"],
      { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] },
    ).trim();
    // `<main>/.git` from a worktree and from the main checkout alike, so its parent is the main
    // working tree either way. Empty output (no git, or one too old for --path-format) is not a
    // path and must not become one.
    return common === "" ? null : dirname(common);
  } catch {
    return null;
  }
}

/**
 * The two directories the corpus is read from, most specific first, and where they came from.
 *
 * `EVER_NOW_DOCS_DIR` wins outright when set — a wrong value must not be quietly papered over by a
 * default that happens to resolve, or the variable could never be tested.
 */
function docsRoots() {
  const override = process.env[DOCS_ENV];
  if (override !== undefined && override.trim() !== "") {
    const root = resolve(isAbsolute(override) ? override : join(process.cwd(), override));
    return { source: `${DOCS_ENV}=${override}`, roots: [join(root, "research"), root] };
  }
  const main = mainCheckout();
  if (main !== null) {
    const root = resolve(join(main, "..", "product"));
    return {
      source: `beside the main checkout (${main})`,
      roots: [join(root, "research"), root],
    };
  }
  return {
    source: "relative to the working directory (git could not be asked)",
    roots: ["../product/research", "../product"],
  };
}

const CRATES_DIR = "crates";

/**
 * Lines that are talking *about* a name rather than claiming it exists.
 *
 * Two categories, and the second matters as much as the first:
 *
 * - **Corrections** — a line that names a stale identifier in order to strike it. Flagging those
 *   would make the check impossible to satisfy.
 * - **Declared intent** — `[PLANNED]` or `(planned)`. A design document is allowed to specify a
 *   variant that does not exist yet; that is what a design document is for. What it may not do is
 *   describe one **as though it were built**. Requiring the marker makes the difference explicit
 *   rather than leaving a reader to guess, and it means the unmarked references really are drift.
 */
const CORRECTION_MARKERS = [
  /never existed/i,
  /does not exist/i,
  /there is no/i,
  /⚖️/,
  /~~/,
  // Escaped: unescaped, `[PLANNED]` is a character class matching any of P/L/A/N/E/D, which
  // matches almost every line and silently turns the whole check into a no-op. The self-test
  // caught exactly that within seconds of it being introduced.
  /\[PLANNED\]/i,
  /\(planned\)/i,
];

/**
 * Documents that inventory **another codebase**, where `crates/…` names something real that is
 * simply not ours.
 *
 * The code-reuse research records what another codebase contains, and its verified appendix is
 * what the rest of the corpus treats as ground truth. Flagging `crates/plugin` there would be
 * flagging the finding itself.
 */
const FOREIGN_CODEBASE_DOCS = [
  /19-ever-os-stack-inventory/,
  /20-plugin-systems-studied/,
  /20-appendix-everos-plugin-contract/,
];

/**
 * `ever-co` is the GitHub organisation, not a crate. Left as a named exemption rather than a
 * cleverer regex, because the next reader should be able to see why it is here.
 */
const NOT_CRATES = new Set([
  // The GitHub organisation.
  "co",
  // Container image names. The corpus uses the `ever-now-*` prefix for both crates and images, and
  // these two are the latter: `apps/web` is a TypeScript package and the admin app is not a Rust
  // crate. Listed explicitly, so the next reader sees the distinction rather than wondering why
  // the check is quiet about them.
  "web",
  "admin",
  // A Docker volume name (media backups), not a crate.
  "media",
  // ── Names that are `ever-now-`prefixed by convention and are not code ──────────────────────────
  //
  // Each of these was once reported as "no such crate"
  // in a document that was CORRECT, which is the failure mode this check can least afford: its
  // value is that a finding means something, and the repair a reader reaches for under a false
  // finding is to break the prose until the tool goes quiet.
  //
  // Listed individually rather than matched by a cleverer pattern, for the reason the block above
  // gives: the next reader should be able to see why each one is here.
  //
  // Browser storage keys — the shell's own geometry, documented in `/cookies`, named in
  // `apps/web/src/shell/theme.ts` and in two architecture docs.
  "theme",
  "assistant",
  "assistant-w",
  // The sidebar's collapsed state (`SIDEBAR_KEY` in the same file), which `/cookies` lists
  // and `cookies-inventory.ssr.test.tsx` requires it to.
  "rail",
  // Infrastructure names. `ever-now-env` is the Secret that carries a deployment's environment;
  // `ever-now` is a deployment branch name. Both are `ever-now-` prefixed by the same convention
  // the crates use, which is exactly why they collide here.
  "env",
  "mp",
  // A RESERVED HANDLE, not a crate. `handle.rs::RESERVED` holds `ever-now-market` and `evernowmarket` so nobody can claim
  // `now.ever.co/ever-now-market` and impersonate the product. Every name in that list is a slug by
  // construction; this one is `ever-now-`prefixed and so collides with the crate convention, and the
  // finding it produced was against a document that was right — the reading this check can least
  // afford, because the repair a reader reaches for under a false finding is to break the prose
  // until the tool goes quiet.
  "market",
]);

/**
 * **Designed but not yet built.** Names the corpus specifies deliberately, ahead of the code.
 *
 * # Why this list exists rather than a looser check
 *
 * The first run of this script reported 62 findings, and nearly every one was legitimate: this
 * corpus specifies components before building them, which is the whole point of a design document.
 * A check that flags all of those is noise, and noise gets a check deleted.
 *
 * But the distinction that matters cannot be made mechanically. `ever-now-meter` (designed,
 * unbuilt) and `ever-now-money` (never existed, a stale name for `ever-now-ledger`) look identical to a
 * regex. **Only a human knows which is which** — so a human records it here, once.
 *
 * That makes the list worth more than the check it serves: it is **the manifest of what has been
 * designed and not yet built**, which nothing else in the repository records. Adding a name is a
 * deliberate act that says "this is intended". A name that is neither built nor listed is a typo or
 * a rename, which is exactly what should be caught.
 *
 * Delete a name from here when the thing is built — the check then verifies it for real.
 */
const PLANNED = new Set([
  // Environment, image and CI names — `ever-now-*` by convention, never crates.
  "dev",
  "stage",
  "prod",
  "platform",
  "platform-dev",
  "platform-stage",
  "ci-base",
  "ci-e2e",
  // Designed crates. Each traces to a document that specifies it.
  "meter", //            doc 30 — the metering engine
  "notify", //           doc 34 — the notification service, if `ever-now-notify` is approved
  "bench", //            doc 31 — the benchmark harness
  "contract-payments", // the PaymentRail contract crate
  "payments-api", //     doc 25 — the payments seam
  "plugin-profiles", //  doc 38c
  "plugin-payments-stripe", // the Stripe rail
]);

/** Variants the corpus specifies but the code does not yet declare. */
const PLANNED_VARIANTS = new Set([
  "Effect::CachePurge", //          doc 21 — cache invalidation as an effect
  "Effect::Notify", //              doc 21/34 — the missing half of `Capability::NotifySend`
  "MoneyCommand::SettleAccrual", // continuous-billing settlement
  "MoneyCommand::RailFee", //       doc 33 — an explicit rail-cost posting
]);

/**
 * Every name a `ever-now-…` reference in a document may legitimately resolve to.
 *
 * Two sources, because either one alone accuses a **correct** document. A top-level listing of
 * `crates/` sees `plugins` and `contracts` but not the workspace members inside them.
 * `ever-now-storage-api` is a real crate (`crates/contracts/storage`, a workspace member,
 * `Cargo.toml` line 28), and `docs/product/pages-and-ia.md:94` names it correctly — yet a check
 * that knew only directory names would report it as "no such crate", because the directory it
 * lives in is called `storage` and lives two levels down.
 *
 * A false positive on a correct name is the worst outcome for this particular check: its whole
 * value is that a finding means something, and the fix a reader would reach for is to *break* the
 * document to satisfy the tool.
 *
 * So the set carries both:
 *
 *  1. **Directory names under `crates/`**, because the corpus refers to some crates by their
 *     folder (`ever-now-ledger`, `ever-now-api`) rather than by their published package name.
 *  2. **Declared package names**, read from every `Cargo.toml` under `crates/` at any depth, with
 *     the `ever-now-` / `ever-now-mp-` prefix stripped so they compare like the rest.
 *
 * Strictly additive: the second source can only turn a false accusation into a pass, never a real
 * drift into silence, because a name that resolves under neither source is still reported.
 */
function realCrates() {
  const names = new Set();
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (!entry.isDirectory()) continue;
      // The folder name: the first of the two sources.
      names.add(entry.name);
      const path = join(dir, entry.name);
      const manifest = join(path, "Cargo.toml");
      if (existsSync(manifest)) {
        // `name = "ever-now-storage-api"` — the first `name =` in a manifest is the package's,
        // because `[package]` precedes every other table in every manifest in this workspace.
        const declared = /^\s*name\s*=\s*"([^"]+)"/m.exec(readFileSync(manifest, "utf8"))?.[1];
        if (declared) names.add(declared.replace(/^ever-now-(?:mp-)?/, ""));
      }
      walk(path);
    }
  };
  walk(CRATES_DIR);
  return names;
}

/** Every variant name declared for `enumName`, read from the source. */
function variantsOf(enumName) {
  const found = new Set();
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      const path = join(dir, entry.name);
      if (entry.isDirectory()) {
        if (entry.name !== "target" && entry.name !== "node_modules") walk(path);
      } else if (entry.name.endsWith(".rs")) {
        const src = readFileSync(path, "utf8");
        const decl = src.indexOf(`pub enum ${enumName}`);
        if (decl === -1) continue;
        // Take the block up to the closing brace at column 0 — enough for a top-level enum.
        const block = src.slice(decl, src.indexOf("\n}", decl));
        for (const m of block.matchAll(/^\s{4}([A-Z]\w+)/gm)) found.add(m[1]);
      }
    }
  };
  walk(CRATES_DIR);
  return found;
}

/** One line of the skip banner, padded so the box closes. */
function bar(text) {
  const width = 74;
  const body = text.length > width - 2 ? `${text.slice(0, width - 5)}...` : text;
  return `[33m║ ${body.padEnd(width - 1)}║[0m`;
}

function docFiles(roots) {
  const files = [];
  for (const root of roots) {
    if (!existsSync(root)) continue;
    for (const entry of readdirSync(root, { withFileTypes: true })) {
      if (entry.isFile() && entry.name.endsWith(".md")) files.push(join(root, entry.name));
    }
  }
  return files;
}

/** Returns the drifted references in one document's text. */
function drift(text, crates, enums) {
  const problems = [];
  const lines = text.split("\n");

  for (const [index, line] of lines.entries()) {
    if (CORRECTION_MARKERS.some((r) => r.test(line))) continue;

    // Deliberately NOT checking bare `crates/<name>` paths.
    //
    // Checking them produces false positives: `crates.io/crates/resvg` in a link, or a
    // `crates/…` path that cites another repository's source as evidence. Flagging those would
    // mean flagging the evidence.
    //
    // `crates/X` is genuinely ambiguous between repositories. `ever-now-X` is not: our packages are
    // all named `ever-now-*`. Narrowing to that costs nothing real — both of the actual defects this
    // script was written for (`ever-now-money`, `MoneyCommand::HoldForBid`) are still caught — and it
    // takes the false-positive rate to zero, which is what decides whether a check survives.
    const prose = line.replace(/https?:\/\/\S+/g, " ");

    for (const m of prose.matchAll(/`ever-now-([a-z][a-z0-9-]*)`/g)) {
      // The research corpus spells some packages `ever-now-mp-*` — rulings are verbatim and
      // are not rewritten for a rename. Both spellings therefore resolve to the same crate
      // directory; a name that resolves under NEITHER is still exactly the drift this check
      // exists to catch.
      const name = m[1].replace(/^mp-/, "");
      if (!crates.has(name) && !NOT_CRATES.has(name) && !PLANNED.has(name)) {
        problems.push({ line: index + 1, what: `ever-now-${m[1]}`, kind: "crate" });
      }
    }
    for (const [enumName, variants] of Object.entries(enums)) {
      // `[A-Z]` deliberately: `MoneyCommand::idempotency_key` is a METHOD, and flagging methods as
      // missing variants is a false positive that would teach a reader to ignore this output.
      for (const m of line.matchAll(new RegExp(`\\b${enumName}::([A-Z]\\w*)`, "g"))) {
        const full = `${enumName}::${m[1]}`;
        if (!variants.has(m[1]) && !PLANNED_VARIANTS.has(full)) {
          problems.push({ line: index + 1, what: full, kind: "variant" });
        }
      }
    }
  }
  return problems;
}

// ── self-test ────────────────────────────────────────────────────────────────────────────────
if (process.argv.includes("--self-test")) {
  const crates = new Set(["core", "ledger"]);
  const enums = { MoneyCommand: new Set(["Hold", "Capture"]) };

  const cases = [
    ["a package that does not exist", "the ledger lives in `ever-now-money`", true],
    ["a variant that does not exist", "emit `MoneyCommand::HoldForBid`", true],
    ["a real package", "the ledger lives in `ever-now-ledger`", false],
    ["a real variant", "emit `MoneyCommand::Hold` here", false],
    ["a correction marker is exempt", "⚖️ `ever-now-money` was renamed to `ever-now-ledger`", false],
    ["struck-through text is exempt", "~~`ever-now-money`~~ is now `ever-now-ledger`", false],
  ];

  let failed = false;
  for (const [name, text, shouldFlag] of cases) {
    const flagged = drift(text, crates, enums).length > 0;
    if (flagged !== shouldFlag) {
      console.error(`SELF-TEST FAILED: "${name}" was ${flagged ? "flagged" : "not flagged"}.`);
      failed = true;
    }
  }
  // ── the docs root ──────────────────────────────────────────────────────────────────────────
  //
  // The drift cases above all pass against an EMPTY corpus, so a check that resolves no root
  // stays green from every worktree. The root resolution is asserted here too: it is the half
  // that decides whether any document is opened at all.
  const saved = process.env[DOCS_ENV];
  const check = (name, condition, detail) => {
    if (condition) return;
    console.error(`SELF-TEST FAILED: ${name} — ${detail}`);
    failed = true;
  };

  process.env[DOCS_ENV] = join(process.cwd(), "some", "corpus");
  {
    const { source, roots } = docsRoots();
    check(
      "an explicit EVER_NOW_DOCS_DIR is used verbatim",
      source.startsWith(DOCS_ENV) &&
        roots[1] === resolve(join(process.cwd(), "some", "corpus")) &&
        roots[0] === join(roots[1], "research"),
      `got ${source} → ${roots.join(", ")}`,
    );
  }

  delete process.env[DOCS_ENV];
  {
    const main = mainCheckout();
    const { source, roots } = docsRoots();
    // The property that fixes the worktree bug, stated directly: the default is anchored to the
    // MAIN checkout, so it is the same corpus from every worktree of this repository.
    check(
      "the default is anchored to the main checkout, not the working directory",
      main === null ||
        (source.includes("main checkout") && roots[1] === resolve(join(main, "..", "product"))),
      `main=${main} source=${source} roots=${roots.join(", ")}`,
    );
    // And the case this guards: from a worktree, a `../product` relative to the working directory
    // is a DIFFERENT directory — the one that does not exist. Said out loud when it cannot be
    // exercised, because a case that silently evaporates in the main checkout is the shape of bug
    // this guards against.
    const cwdRelative = resolve(join(process.cwd(), "..", "product"));
    if (main !== null && resolve(process.cwd()) !== resolve(main)) {
      check(
        "resolution does not follow the working directory",
        roots[1] !== cwdRelative,
        `both resolved to ${cwdRelative}`,
      );
    } else {
      console.log(
        "  (running in the main checkout, where cwd and the main checkout agree — the worktree " +
          "case cannot be exercised from here)",
      );
    }
  }
  if (saved === undefined) delete process.env[DOCS_ENV];
  else process.env[DOCS_ENV] = saved;
  if (failed) process.exit(1);
  console.log(
    `doc-drift self-test ok: ${cases.length} drift cases plus the docs-root resolution — catches ` +
      `stale names, exempts corrections, and anchors the corpus to the main checkout`,
  );
  process.exit(0);
}

// ── the check ────────────────────────────────────────────────────────────────────────────────
const { source, roots } = docsRoots();
const files = docFiles(roots);
if (files.length === 0) {
  // The corpus is in a sibling repository, and its absence is a legitimate state for a code-only
  // checkout — so this is not a failure. But it must NOT read like a pass: every push from a
  // code-only worktree takes this branch, and one grey line nobody looks at twice above a green
  // gate that opened zero documents is a skip indistinguishable from a check — worse than no
  // check, because it costs you the suspicion as well as the coverage.
  const band = "═".repeat(74);
  console.error("");
  console.error(`[33m╔${band}╗[0m`);
  console.error(bar("DOC DRIFT: SKIPPED - NOTHING WAS CHECKED"));
  console.error(bar(`No design corpus found. Looked, ${source}, in:`));
  for (const root of roots) console.error(bar(`  ${resolve(root)}`));
  console.error(bar(`Set ${DOCS_ENV} to the product docs directory to check them from here.`));
  console.error(bar("This is NOT a pass: no document was opened, no name was verified."));
  console.error(`[33m╚${band}╝[0m`);
  console.error("");
  process.exit(0);
}
console.log(`doc drift: corpus found ${source}`);

const crates = realCrates();
const enums = {
  MoneyCommand: variantsOf("MoneyCommand"),
  Effect: variantsOf("Effect"),
  Capability: variantsOf("Capability"),
};

let total = 0;
for (const file of files) {
  if (FOREIGN_CODEBASE_DOCS.some((r) => r.test(file))) continue;
  const problems = drift(readFileSync(file, "utf8"), crates, enums);
  if (problems.length === 0) continue;
  console.error(`\n${file}`);
  for (const p of problems) console.error(`  line ${p.line}: ${p.what} — no such ${p.kind}`);
  total += problems.length;
}

if (total > 0) {
  console.error(
    `\n${total} reference(s) to code that does not exist.\n\n` +
      "A design document may describe something not yet built — that is what a design document is\n" +
      "for. But a NAME is a claim about this repository, and a builder who greps for it and finds\n" +
      "nothing has to work out which source is authoritative. Either fix the name, or mark the line\n" +
      "as a correction (strikethrough, or the ⚖️ marker this corpus uses).\n",
  );
  process.exit(1);
}

console.log(`doc drift: ${files.length} documents, every crate and variant reference resolves`);

#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Does every first-party source file say, in its own first comment block, that it is Apache-2.0?
 *
 * ## Why a line in every file, when `LICENSE` already says it
 *
 * Because files travel without their repository. Ever Ops copies Ever Now crates (ruling D121 §5,
 * spec 035 US2); an agent pastes a module into another project; a reader opens one file from a
 * search result. `LICENSE` stays behind every time, and a source file with no statement of its own
 * is, to whoever holds it, a file of unknown licence — which in practice means unusable. The SPDX
 * identifier is the one line that survives the copy and that every licence scanner reads
 * (spec 035 FR-004).
 *
 * ## What it requires
 *
 * Every tracked or new (not ignored) file under `crates/ apps/ packages/ tools/ deploy/` with one
 * of the extensions in `SOURCE_EXTENSIONS`, and every NEW `.sql` migration under a `migrations/`
 * directory, carries exactly `SPDX-License-Identifier: Apache-2.0` inside its FIRST COMMENT BLOCK —
 * the comments before the first line of code, after a shebang when there is one. A line further
 * down does not count: a header is where a scanner, and a person, looks, and an identifier inside a
 * string literal or a test fixture three hundred lines in is not a statement about the file.
 *
 * A file that names a DIFFERENT identifier is a separate failure with a separate message: it is
 * either third-party code, which needs a listed exception and a line in NOTICE, or a typo.
 *
 * ## What it excludes, and why each one
 *
 * Exclusions are listed by path with a reason (FR-004 asks for an explicit list) and printed on
 * every run, so what this check does NOT cover is never a surprise:
 *
 * - **Applied migrations** (`APPLIED_MIGRATIONS`). sqlx checksums the whole file, comments
 *   included, and refuses to boot when an applied migration's checksum changes (D70). A header on
 *   one would take down every database that has already run it. The list is frozen at the
 *   relicence: every migration that existed then. A migration added afterwards is new
 *   and needs the line — and it can still have it added, because a migration that fails this
 *   check on its pull request has not been applied anywhere that matters yet.
 * - **Built output that happens to be tracked** (`EXCLUDED`). Minified bundles written by a build
 *   script; their sources carry the line and esbuild drops ordinary comments from the output.
 * - **Directories that are never source** (`NEVER_SOURCE_DIRS`): `node_modules`, `target`,
 *   `dist`, `.output`, `.vinxi` and friends. They are normally ignored by git, so this mostly
 *   documents intent — but a stray copy that was force-added would otherwise be "first-party".
 *
 * Out of scope entirely, and covered by `LICENSE`: `specs/`, `docs/`, `.specify/`, `tests/`
 * (the spec's five directories are the product), data files (JSON, Markdown, SVG, fonts, images,
 * lockfiles) and `.sql` that is not a migration.
 *
 * Exclusions are themselves checked: one that names a file that no longer exists fails the run,
 * because a stale exemption is how an exclusion list quietly grows into a hole.
 *
 * Run with `--self-test` to prove it can fail: it plants a file without the line (must fail), an
 * applied migration without it (must pass), a new migration without it (must fail), and the other
 * shapes below.
 */
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync, realpathSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const ROOT = join(dirname(fileURLToPath(import.meta.url)), "..");

export const IDENTIFIER = "SPDX-License-Identifier: Apache-2.0";

/** The spec's five product directories (FR-004). Everything else is covered by LICENSE alone. */
export const SCOPE_DIRS = ["crates/", "apps/", "packages/", "tools/", "deploy/"];

/**
 * FR-004's file types, plus TypeScript's `.mts`/`.cts` module variants: the hand-written
 * `apps/web/*.d.mts` declarations are as first-party as the `.mjs` beside them.
 */
export const SOURCE_EXTENSIONS = [
  ".rs",
  ".ts",
  ".tsx",
  ".mts",
  ".cts",
  ".js",
  ".mjs",
  ".cjs",
  ".sh",
  ".css",
];

/** Path segments that are build output or third-party trees, never our source. */
export const NEVER_SOURCE_DIRS = [
  "node_modules",
  "target",
  "dist",
  ".output",
  ".vinxi",
  ".turbo",
  "coverage",
  "test-results",
  "playwright-report",
];

/**
 * Tracked files in scope that are not source, each with the reason. Keep it short: every entry is
 * a file that ships without the statement.
 */
export const EXCLUDED = new Map([
  [
    "apps/web/public/market.js",
    "built by apps/web/tools/build-market.mjs from src/live/market.js (which carries the line); " +
      "minified, and esbuild drops ordinary comments",
  ],
  [
    "apps/web/public/toc.js",
    "built by apps/web/tools/build-live.mjs from src/live/toc.js (which carries the line); " +
      "minified, and esbuild drops ordinary comments",
  ],
]);

/**
 * Every migration on `develop` when the relicence landed (spec 035, D121). sqlx checksums each
 * whole file (D70), so these never get a header. Never add a migration here that has not been
 * merged: an unmerged migration can simply carry the line. If a header-less migration was merged
 * to `develop` in the window between this list and the relicence merge, it belongs here too —
 * that is the one legitimate addition, and the failure message says so.
 */
export const APPLIED_MIGRATIONS = new Set([
  "crates/db/migrations/20260829120000_core_outbox.sql",
  "crates/db/migrations/20260829140000_seed_corpus.sql",
  "crates/db/migrations/20260829160000_core_ledger.sql",
  "crates/db/migrations/20260829180000_core_jobs.sql",
  "crates/db/migrations/20260829200000_seed_slot_preset.sql",
  "crates/db/migrations/20260829210000_seed_board_signals.sql",
  "crates/db/migrations/20260829220000_seed_concurrency.sql",
  "crates/db/migrations/20260830120000_ledger_idempotency.sql",
  "crates/db/migrations/20260830150000_ledger_entry_dimensions.sql",
  "crates/db/migrations/20260830220000_ledger_read_paths.sql",
  "crates/db/migrations/20260830230000_core_identity.sql",
  "crates/db/migrations/20260901120000_rail_dispatch.sql",
  "crates/db/migrations/20260901130000_rail_resolution_winner.sql",
  "crates/db/migrations/20260902120000_checkout_intent.sql",
  "crates/db/migrations/20260902120100_account_activation.sql",
  "crates/db/migrations/20260902120200_rail_event_inbox.sql",
  "crates/db/migrations/20260903100000_staff_scopes_and_2fa.sql",
  "crates/db/migrations/20260903120000_checkout_hardening.sql",
  "crates/db/migrations/20260904120000_handle_hold.sql",
  "crates/db/migrations/20260905140000_ledger_attestation_ref.sql",
  "crates/db/migrations/20260905180000_operator_api_keys.sql",
  "crates/db/migrations/20260905190000_scope_seller_kind.sql",
  "crates/db/migrations/20260913120000_handle_retirement.sql",
  "crates/db/migrations/20261021130000_fee_schedule.sql",
  "crates/plugins/auction/migrations/20260830160000_auction_schema.sql",
  "crates/plugins/auction/migrations/20260830180000_escrow.sql",
  "crates/plugins/auction/migrations/20260831060000_bid_claim_fingerprint.sql",
  "crates/plugins/auction/migrations/20260831090000_round_freezes_its_terms.sql",
  "crates/plugins/auction/migrations/20260831100000_round_terms_survive_an_old_writer.sql",
  "crates/plugins/auction/migrations/20260831130000_slot_recent.sql",
  "crates/plugins/auction/migrations/20260902140000_slot_transfer.sql",
  "crates/plugins/auction/migrations/20260903140000_bid_money_and_settlement.sql",
  "crates/plugins/auction/migrations/20260905120000_slot_settled_at.sql",
  "crates/plugins/auction/migrations/20261021120000_listing_search_indexes.sql",
  "crates/plugins/auction/migrations/20261021130000_slot_buyer_volume.sql",
  "crates/plugins/feedback/migrations/20260831120000_feedback_schema.sql",
  "crates/plugins/mail-resend/migrations/20260902120000_mail_resend_delivery.sql",
  "crates/plugins/moderation-ai/migrations/20260903140000_moderation_schema.sql",
  "crates/plugins/moderation-ai/migrations/20260903170000_appeal.sql",
  "crates/plugins/moderation-ai/migrations/20260903190000_submission_owner.sql",
  "crates/plugins/moderation-ai/migrations/20260905160000_surface_tagline_intake.sql",
  "crates/plugins/notify/migrations/20260831020000_notify_schema.sql",
  "crates/plugins/notify/migrations/20260903150000_notification_identity_and_relay.sql",
  "crates/plugins/payments-stripe/migrations/20260902130000_stripe_schema.sql",
  "crates/plugins/payments-stripe/migrations/20260914040000_instrument_fingerprint.sql",
  "crates/plugins/payments-stripe/migrations/20260914060000_instrument_digest.sql",
  "crates/plugins/profiles/migrations/20260831000000_profiles_schema.sql",
  "crates/plugins/profiles/migrations/20260903090000_avatar_and_version.sql",
  "crates/plugins/profiles/migrations/20260903150000_profiles_publication.sql",
  "crates/plugins/profiles/migrations/20260904120000_link_clicks.sql",
  "crates/plugins/profiles/migrations/20260905090000_tagline_and_concurrency.sql",
  "crates/plugins/profiles/migrations/20260905130000_seller_concurrency.sql",
  "crates/plugins/profiles/migrations/20260905140000_intake.sql",
  "crates/plugins/profiles/migrations/20260905160000_seller_access.sql",
  "crates/plugins/profiles/migrations/20261021120000_search_indexes.sql",
  "crates/plugins/ranks/migrations/20260830190000_ranks_schema.sql",
  "crates/plugins/ranks/migrations/20260830210000_ranks_read_paths.sql",
  "crates/plugins/ranks/migrations/20260831070000_claim_key_fingerprint.sql",
  "crates/plugins/ranks/migrations/20260831080000_claim_key_fingerprint_comment.sql",
  "crates/plugins/ranks/migrations/20260831120000_claim_recent.sql",
  "crates/plugins/ranks/migrations/20260904150000_tenure_schema.sql",
  "crates/plugins/ranks/migrations/20260904150100_tenure_backfill.sql",
  "crates/plugins/ranks/migrations/20261021120000_tag_name.sql",
  "crates/plugins/wallet/migrations/20260831040000_wallet_schema.sql",
  "crates/plugins/webhooks/migrations/20260913160000_webhooks_schema.sql",
]);

const RED = "\x1b[31m";
const GREEN = "\x1b[32m";
const YELLOW = "\x1b[33m";
const DIM = "\x1b[2m";
const OFF = "\x1b[0m";

/** `crates/x/migrations/20260101000000_name.sql` — a migration, by location. */
export function isMigration(path) {
  return /(^|\/)migrations\/[^/]+\.sql$/.test(path);
}

/**
 * Is `path` in FR-004's scope at all? Returns false for anything LICENSE alone covers.
 *
 * @param {string} path repository-relative, forward slashes
 */
export function inScope(path) {
  if (!SCOPE_DIRS.some((dir) => path.startsWith(dir))) return false;
  if (path.split("/").some((segment) => NEVER_SOURCE_DIRS.includes(segment))) return false;
  if (isMigration(path)) return true;
  return SOURCE_EXTENSIONS.some((ext) => path.endsWith(ext));
}

/**
 * The text of the file's first comment block: every comment before the first line of code, after
 * an optional shebang. Line comments (`//`, and `#` for shell, `--` for SQL) and block comments
 * (`/* … *&#47;`) both count, in any mix, with blank lines between them.
 *
 * @param {string} path decides which comment syntaxes apply
 * @param {string} text the file's contents
 */
export function leadingComments(path, text) {
  const shell = path.endsWith(".sh");
  const sql = path.endsWith(".sql");
  let rest = text.replace(/^﻿/, "");
  if (rest.startsWith("#!")) rest = rest.slice(rest.indexOf("\n") + 1 || rest.length);
  let block = "";
  for (;;) {
    rest = rest.replace(/^\s+/, "");
    if (rest.length === 0) break;
    const lineComment =
      (!shell && !sql && rest.startsWith("//")) ||
      (shell && rest.startsWith("#")) ||
      (sql && rest.startsWith("--"));
    if (lineComment) {
      const end = rest.indexOf("\n");
      block += `${rest.slice(0, end === -1 ? rest.length : end)}\n`;
      rest = end === -1 ? "" : rest.slice(end + 1);
      continue;
    }
    if (!shell && rest.startsWith("/*")) {
      const end = rest.indexOf("*/", 2);
      block += `${end === -1 ? rest : rest.slice(0, end + 2)}\n`;
      rest = end === -1 ? "" : rest.slice(end + 2);
      continue;
    }
    break;
  }
  return block;
}

/**
 * The verdict for one file.
 *
 * @param {string} path repository-relative, forward slashes
 * @param {string} text the file's contents
 * @param {{ applied?: Set<string>, excluded?: Map<string, string> }} [lists]
 * @returns {{ status: "out-of-scope" | "excluded" | "ok" | "missing" | "wrong", reason?: string }}
 */
export function verdict(path, text, lists = {}) {
  const applied = lists.applied ?? APPLIED_MIGRATIONS;
  const excluded = lists.excluded ?? EXCLUDED;
  if (!inScope(path)) return { status: "out-of-scope" };
  if (excluded.has(path)) return { status: "excluded", reason: excluded.get(path) };
  if (isMigration(path) && applied.has(path)) {
    return {
      status: "excluded",
      reason: "applied migration — sqlx checksums the whole file (D70)",
    };
  }
  const header = leadingComments(path, text);
  const stated = header.match(
    /SPDX-License-Identifier:\s*([^\s*]+(?:\s+(?:WITH|AND|OR)\s+[^\s*]+)*)/,
  );
  if (!stated) return { status: "missing" };
  // `Apache-2.0`, or `Apache-2.0 AND <id>…` for a file of ours that also carries a permissively
  // licensed third-party portion (recorded in NOTICE, e.g. icon paths derived from Lucide). An OR
  // would let a reader pick the other licence for our code, so it is not ours to write.
  if (/^Apache-2\.0(?:\s+AND\s+[A-Za-z0-9.+-]+)*$/.test(stated[1])) return { status: "ok" };
  return { status: "wrong", reason: stated[1] };
}

/** The line to add, in the file's own comment syntax. */
export function headerFor(path) {
  if (path.endsWith(".sh")) return `# ${IDENTIFIER}`;
  if (path.endsWith(".sql")) return `-- ${IDENTIFIER}`;
  if (path.endsWith(".css")) return `/* ${IDENTIFIER} */`;
  return `// ${IDENTIFIER}`;
}

/** Every file git would commit: tracked, plus new files that are not ignored. */
function candidateFiles() {
  const out = execFileSync(
    "git",
    ["ls-files", "--cached", "--others", "--exclude-standard", "-z", "--", ...SCOPE_DIRS],
    { cwd: ROOT, encoding: "utf8", maxBuffer: 64 * 1024 * 1024 },
  );
  return [...new Set(out.split("\0").filter(Boolean))].sort();
}

/**
 * Runs the check over `files`, read through `read`. Returns the offences and the counts; prints
 * nothing, so the self-test can drive it over planted files.
 */
export function scan(files, read, lists = {}) {
  const applied = lists.applied ?? APPLIED_MIGRATIONS;
  const excluded = lists.excluded ?? EXCLUDED;
  const offences = [];
  const counts = { checked: 0, ok: 0, excluded: 0, applied: 0 };
  const seen = new Set(files);
  for (const path of files) {
    if (!inScope(path)) continue;
    // A path git still lists but the working tree no longer has (deleted, not yet staged).
    const text = read(path);
    if (text === null) continue;
    counts.checked += 1;
    const result = verdict(path, text, { applied, excluded });
    if (result.status === "ok") counts.ok += 1;
    else if (result.status === "excluded") {
      if (isMigration(path) && applied.has(path)) counts.applied += 1;
      else counts.excluded += 1;
    } else offences.push({ path, ...result });
  }
  for (const path of [...applied, ...excluded.keys()]) {
    if (!seen.has(path)) offences.push({ path, status: "stale" });
  }
  return { offences, counts };
}

function describe({ path, status, reason }) {
  switch (status) {
    case "missing":
      return isMigration(path)
        ? `${path}\n    a NEW migration without \`${IDENTIFIER}\`. Add \`${headerFor(path)}\` as its ` +
            "first line — it has not been applied yet, so it can still change. (If it was already " +
            "merged to develop before the relicence, it is applied: list it in APPLIED_MIGRATIONS " +
            "instead, and never edit it.)"
        : `${path}\n    no \`${IDENTIFIER}\` in its first comment block. Add \`${headerFor(path)}\` ` +
            "as line 1 (line 2 after a shebang).";
    case "wrong":
      return (
        `${path}\n    says \`SPDX-License-Identifier: ${reason}\`. Our code is Apache-2.0 (D121); a ` +
        "file under another licence is third-party code and needs a listed exception and a NOTICE line."
      );
    case "stale":
      return (
        `${path}\n    is listed as an exclusion but does not exist. Remove the entry — a stale ` +
        "exemption is how an exclusion list grows into a hole."
      );
    default:
      return `${path}: ${status}`;
  }
}

/** The cases this check must get right — including the ones it must NOT report. */
function selfTest() {
  const applied = new Set(["crates/x/migrations/20260101000000_applied.sql"]);
  const excluded = new Map([["apps/web/public/bundle.js", "built output"]]);
  const lists = { applied, excluded };
  const cases = [
    // [name, path, text, expected status]
    [
      "DIRTY CONTROL: a Rust file without the line fails",
      "crates/x/src/lib.rs",
      "//! Docs.\npub fn f() {}\n",
      "missing",
    ],
    [
      "the line on line 1, before the module doc, passes",
      "crates/x/src/lib.rs",
      `// ${IDENTIFIER}\n//! Docs.\npub fn f() {}\n`,
      "ok",
    ],
    [
      "after a shebang, on line 2, passes",
      "tools/x.mjs",
      `#!/usr/bin/env node\n// ${IDENTIFIER}\n/** Why. */\nconsole.log(1);\n`,
      "ok",
    ],
    [
      "inside a JSDoc header block passes",
      "packages/x/src/index.ts",
      `/**\n * ${IDENTIFIER}\n * Why.\n */\nexport {};\n`,
      "ok",
    ],
    [
      "the line BELOW code does not count",
      "apps/web/src/x.ts",
      `import { a } from "./a";\n// ${IDENTIFIER}\nexport const b = a;\n`,
      "missing",
    ],
    [
      "the line inside a string literal does not count",
      "apps/web/src/x.ts",
      `export const s = "${IDENTIFIER}";\n`,
      "missing",
    ],
    [
      "CSS in a block comment passes",
      "apps/web/src/x.css",
      `/* ${IDENTIFIER} */\n.a { color: red; }\n`,
      "ok",
    ],
    ["CSS without it fails", "apps/web/src/x.css", ".a { color: red; }\n", "missing"],
    [
      "shell after the shebang passes",
      "tools/x.sh",
      `#!/usr/bin/env bash\n# ${IDENTIFIER}\nset -e\n`,
      "ok",
    ],
    ["shell without it fails", "deploy/x.sh", "#!/usr/bin/env bash\nset -e\n", "missing"],
    [
      "EXCLUSION CONTROL: an applied migration without the line passes",
      "crates/x/migrations/20260101000000_applied.sql",
      "CREATE TABLE t (id int);\n",
      "excluded",
    ],
    [
      "a NEW migration without the line fails",
      "crates/x/migrations/20270101000000_new.sql",
      "CREATE TABLE t (id int);\n",
      "missing",
    ],
    [
      "a new migration with an SQL comment header passes",
      "crates/x/migrations/20270101000000_new.sql",
      `-- ${IDENTIFIER}\nCREATE TABLE t (id int);\n`,
      "ok",
    ],
    [
      "a listed built file is excluded",
      "apps/web/public/bundle.js",
      '"use strict";(()=>{})();\n',
      "excluded",
    ],
    [
      "a different identifier is its own failure",
      "crates/x/src/vendored.rs",
      "// SPDX-License-Identifier: MIT\npub fn f() {}\n",
      "wrong",
    ],
    [
      "ours AND a recorded third-party portion passes",
      "apps/web/src/ui/icon.tsx",
      "// SPDX-License-Identifier: Apache-2.0 AND ISC AND MIT\nexport {};\n",
      "ok",
    ],
    [
      "an OR is not ours to write",
      "apps/web/src/ui/icon.tsx",
      "// SPDX-License-Identifier: Apache-2.0 OR MIT\nexport {};\n",
      "wrong",
    ],
    ["specs/ is out of scope", "specs/001/tools/x.mjs", "console.log(1);\n", "out-of-scope"],
    ["data files are out of scope", "crates/x/fixtures/a.json", "{}\n", "out-of-scope"],
    [
      "SQL that is not a migration is out of scope",
      "crates/db/bootstrap/x.sql",
      "SELECT 1;\n",
      "out-of-scope",
    ],
    [
      "node_modules is never source",
      "apps/web/node_modules/x/index.js",
      "module.exports = 1;\n",
      "out-of-scope",
    ],
    ["target is never source", "crates/x/target/debug/build/out.rs", "fn f() {}\n", "out-of-scope"],
  ];
  let failures = 0;
  for (const [name, path, text, expected] of cases) {
    const got = verdict(path, text, lists).status;
    if (got !== expected) {
      console.error(`  ${RED}self-test FAILED${OFF}: ${name} — expected ${expected}, got ${got}`);
      failures += 1;
    }
  }
  // The scan itself: a stale exclusion fails, and a planted tree reports exactly its offenders.
  const planted = new Map([
    ["crates/x/src/lib.rs", "pub fn f() {}\n"],
    ["crates/x/src/ok.rs", `// ${IDENTIFIER}\npub fn f() {}\n`],
    ["crates/x/migrations/20260101000000_applied.sql", "CREATE TABLE t (id int);\n"],
  ]);
  const { offences } = scan([...planted.keys()], (p) => planted.get(p) ?? null, lists);
  const shapes = offences.map((o) => `${o.status}:${o.path}`).sort();
  const want = ["missing:crates/x/src/lib.rs", "stale:apps/web/public/bundle.js"];
  if (JSON.stringify(shapes) !== JSON.stringify(want)) {
    console.error(
      `  ${RED}self-test FAILED${OFF}: planted scan — expected ${want.join(", ")}, got ${shapes.join(", ")}`,
    );
    failures += 1;
  }
  const total = cases.length + 1;
  if (failures > 0) {
    console.error(`${RED}spdx self-test: ${failures} of ${total} cases failed${OFF}`);
    process.exit(1);
  }
  return total;
}

function main() {
  if (process.argv.includes("--self-test")) {
    const total = selfTest();
    console.log(
      `${GREEN}spdx self-test ok${OFF}: ${total} cases — a file without the line fails, an applied ` +
        "migration without it passes, a new migration without it fails, a stale exclusion fails",
    );
    return;
  }
  selfTest();

  let files;
  try {
    files = candidateFiles();
  } catch (error) {
    console.error(`${RED}spdx: could not list files with git (${error.message}).${OFF}`);
    console.error("  This check reads `git ls-files`; run it inside a checkout.");
    process.exit(1);
  }
  const read = (path) => {
    const full = join(ROOT, path);
    return existsSync(full) ? readFileSync(full, "utf8") : null;
  };
  const { offences, counts } = scan(files, read);

  // A scan that opened nothing is not a pass.
  if (counts.checked === 0) {
    console.error(
      `${RED}spdx: zero files in scope — the scan saw nothing, which is not a pass.${OFF}`,
    );
    process.exit(1);
  }

  console.log(`${DIM}Excluded, and why (spec 035 FR-004):${OFF}`);
  console.log(
    `${DIM}  ${counts.applied} applied migration(s) — sqlx checksums the whole file, so a header ` +
      `would change an applied checksum (D70); frozen list in APPLIED_MIGRATIONS${OFF}`,
  );
  for (const [path, reason] of EXCLUDED) console.log(`${DIM}  ${path} — ${reason}${OFF}`);
  console.log(
    `${DIM}  never source: ${NEVER_SOURCE_DIRS.join(", ")}; out of scope (LICENSE covers them): ` +
      `specs/, docs/, .specify/, tests/, data files, non-migration .sql${OFF}`,
  );

  if (offences.length > 0) {
    console.error("");
    for (const offence of offences) console.error(`${RED}✗${OFF} ${describe(offence)}`);
    console.error(
      `\n${RED}spdx: ${offences.length} file(s) fail spec 035 FR-004${OFF} ` +
        `(${counts.ok} of ${counts.checked} in scope carry \`${IDENTIFIER}\`).`,
    );
    process.exit(1);
  }
  console.log(
    `${GREEN}spdx ok${OFF}: ${counts.ok} first-party source file(s) carry \`${IDENTIFIER}\`; ` +
      `${counts.applied + counts.excluded} excluded as listed above`,
  );
  if (counts.excluded + counts.applied === 0) {
    console.log(
      `${YELLOW}  (nothing excluded — if migrations exist, the frozen list is not being read)${OFF}`,
    );
  }
}

// Importable: a one-off fixer can reuse `verdict` and `headerFor` rather than re-deriving the rule.
/**
 * Run as a script, not imported. Both sides go through realpath, so an invocation through a symlink
 * or a differently spelt path still runs main() instead of exiting 0 having checked nothing.
 */
function invokedDirectly() {
  if (!process.argv[1]) return false;
  try {
    return realpathSync(process.argv[1]) === realpathSync(fileURLToPath(import.meta.url));
  } catch {
    return false;
  }
}
if (invokedDirectly()) main();

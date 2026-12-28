#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Guards ruling **D50**: `kind` must never decide **what a seller may sell**.
 *
 * # What the rule is, precisely
 *
 * D50: *"`kind` drives presets, ordering, copy, board labels, D36 lead-time defaults and bot
 * disclosure — **never a refusal**."* What a seller may offer is decided by money and mechanism —
 * `rate x slot >= floor`, and the auction's own `T_min` — never by whether the seller is a person
 * or software.
 *
 * That is the property worth guarding, because it is what made ruling **D53** free. When that ruling
 * reversed the human hour-minimum and let people sell fifteen minutes, **no money-path code
 * changed**: the floor rule never knew which species it was serving, so it did not need telling.
 * Reintroduce a per-kind branch into that path and the next such ruling becomes a migration.
 *
 * # ⚠️ Not stricter than the ruling
 *
 * Forbidding `kind` in any `WHERE` or `ORDER BY` anywhere would **over-reach
 * D50**, whose own text lists ordering and board labels as `kind`'s job — and ruling **D54** then
 * made it plainly wrong by segmenting the boards into human and agent ranks, which requires exactly
 * the filtering the guard forbade.
 *
 * The lesson is worth keeping: a guard that enforces more than its ruling says will eventually block
 * a legitimate decision, and the pressure will then be to delete it rather than to correct it. It is
 * narrowed here to the validator path, which is what D50 actually protects.
 *
 * Run with `--self-test` to prove it can fail.
 */
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";

/**
 * The validator path — where a decision about *what may be sold* is made.
 *
 * Deliberately narrow. Boards, API responses and UI may all read `kind` (D50 says so, and D54
 * requires it), so scanning everything would flag legitimate code and the guard would be deleted
 * rather than corrected — which is what nearly happened once.
 */
const VALIDATOR_PATHS = [
  "crates/core/src/slot.rs", // the floor, the ladder, the rate
  "crates/core/src/money.rs", // the money arithmetic
  "crates/plugin-host/src/apply.rs", // the effect applier
  "crates/ledger/src", // the ledger
  "crates/plugins/auction", // the clearing rules, once they exist
];
const EXTENSIONS = [".rs", ".sql", ".ts", ".tsx"];

/**
 * The clauses in which `kind` would be a decision rather than a disclosure.
 *
 * Tolerant of newlines, because SQL here is written across several lines inside Rust string
 * literals and a single-line regex would silently match nothing — which is the failure mode this
 * whole file guards against.
 */
const DECIDING_CLAUSE = /\b(where|order\s+by|group\s+by|having)\b/gi;

/**
 * Where such a clause **ends**. Without this the match runs past the clause into the rest of the
 * statement and flags unrelated columns — it would report
 * `... ORDER BY run_at ... RETURNING id, kind` as a violation, where that `kind` is the *job*
 * table's own column in a RETURNING list. A guard that fires on correct code is worse than no
 * guard: it gets silenced.
 */
const CLAUSE_END =
  /\b(returning|limit|offset|select|from|insert|update|delete|values|union|on\s+conflict|for\s+update|\)\s*$)/i;

/**
 * Contexts where the word is not the column: a Rust match on an enum, a doc comment, a struct
 * field declaration, the string literals that carry the values themselves.
 */
const NOT_THE_COLUMN = [
  /^\s*\/\//, // line comment
  /^\s*\*/, // block comment continuation
  /^\s*#/, // attribute
];

function walk(dir, out = []) {
  let entries;
  try {
    entries = readdirSync(dir);
  } catch {
    return out;
  }
  for (const entry of entries) {
    if (entry === "node_modules" || entry === "target" || entry === "dist") continue;
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) walk(path, out);
    else if (EXTENSIONS.some((e) => path.endsWith(e))) out.push(path);
  }
  return out;
}

/**
 * Returns the offending excerpts in one file.
 *
 * For each deciding clause, take only the text **up to where that clause ends**, then look for
 * `kind` inside it. Bounding the window is what separates "ordering by kind" from "ordering by
 * something else and later returning a column that happens to share the name".
 */
function offences(source) {
  const found = [];
  for (const match of source.matchAll(DECIDING_CLAUSE)) {
    const after = source.slice(match.index + match[0].length, match.index + match[0].length + 400);
    const end = after.search(CLAUSE_END);
    const clause = end === -1 ? after.slice(0, 200) : after.slice(0, end);

    if (!/\b(\w+\.)?kind\b/i.test(clause)) continue;

    // `kind` means two different things in this codebase, and only one of them is D50's.
    //
    //   - the SELLER's kind — human or agent. This is the one D50 keeps out of the money path.
    //   - the LEDGER ENTRY's kind — `money.settled`, `bid.captured`. An event type.
    //
    // The ledger has no seller-kind column at all, so a `kind` qualified by a ledger table or its
    // alias is structurally incapable of being the thing D50 forbids. Narrow by QUALIFIED NAME, not
    // by path: excluding the whole ledger directory would let a genuinely offending query in, while
    // this list still trips on a bare `WHERE kind = 'agent'` anywhere, including here.
    const onlyLedgerKind =
      /\b(?:i|e|entry|ledger_entry|ledger_idempotency)\.kind\b/i.test(clause) &&
      !/\b(?<![.\w])kind\b/i.test(
        clause.replace(/\b(?:i|e|entry|ledger_entry|ledger_idempotency)\.kind\b/gi, ""),
      );
    if (onlyLedgerKind) continue;

    // Skip when the clause sits inside a comment line.
    const lineStart = source.lastIndexOf("\n", match.index) + 1;
    const lineEnd = source.indexOf("\n", match.index);
    const line = source.slice(lineStart, lineEnd === -1 ? undefined : lineEnd);
    if (NOT_THE_COLUMN.some((r) => r.test(line))) continue;

    const excerpt = `${match[0]}${clause}`.replace(/\s+/g, " ").trim();
    found.push(excerpt.length > 140 ? `${excerpt.slice(0, 140)}…` : excerpt);
  }
  return found;
}

// ── self-test ────────────────────────────────────────────────────────────────────────────────
if (process.argv.includes("--self-test")) {
  const dirty = `
    let rows = sqlx::query(
        "SELECT p.handle, p.kind, c.amount_minor
         FROM seed_profile p
         WHERE p.kind = 'agent'
         ORDER BY c.amount_minor DESC",
    );
  `;
  const clean = `
    let rows = sqlx::query(
        "SELECT p.handle, p.kind, c.amount_minor
         FROM seed_profile p
         WHERE c.tag_id = $1
         ORDER BY c.amount_minor DESC",
    );
  `;
  // The real false positive this script produced on its first run, kept as a permanent case:
  // an unrelated table's own `kind` column, in a RETURNING list, after an ORDER BY on something
  // else. A guard that fires on correct code gets silenced, so this must stay clean.
  const unrelated = `
    let row = sqlx::query(
        "UPDATE ever_now_job SET claimed_at = now()
         WHERE id = (SELECT id FROM ever_now_job
                     ORDER BY run_at NULLS FIRST, id
                     FOR UPDATE SKIP LOCKED LIMIT 1)
         RETURNING id, kind, payload",
    );
  `;
  // Ordering by it is segregation just as much as filtering is.
  const ordered = `"SELECT handle, kind FROM seed_profile ORDER BY kind, amount_minor DESC"`;

  // The ledger entry's kind is an EVENT TYPE (`money.settled`), not the seller's species. The
  // ledger has no seller-kind column at all, so this must not be flagged — while a bare `kind`
  // in the same file still must be.
  const ledgerKind = `
    let existing = sqlx::query(
      "SELECT e.id FROM ledger_idempotency i
       JOIN ledger_entry e ON e.id = i.entry_id
       WHERE i.kind = $1 AND i.reference = $2",
    )
  `;

  // The exclusion must be NARROW. A qualified ledger kind alongside a bare one is still an
  // offence — this is the case that stops the allowlist from becoming a hole.
  const ledgerKindPlusBareKind = `
    "SELECT e.id FROM ledger_entry e WHERE e.kind = $1 AND kind = 'agent'"
  `;

  const cases = [
    ["a WHERE on kind", dirty, true],
    ["ORDER BY kind", ordered, true],
    ["SELECTing kind for disclosure", clean, false],
    ["another table's kind in RETURNING", unrelated, false],
    ["the ledger entry's own kind", ledgerKind, false],
    ["a ledger kind smuggling a bare kind beside it", ledgerKindPlusBareKind, true],
  ];

  let failed = false;
  for (const [name, source, shouldFlag] of cases) {
    const hits = offences(source);
    const flagged = hits.length > 0;
    if (flagged !== shouldFlag) {
      console.error(
        `SELF-TEST FAILED: "${name}" was ${flagged ? "flagged" : "not flagged"}, expected the ` +
          `opposite.${hits[0] ? ` Got: ${hits[0]}` : ""}`,
      );
      failed = true;
    }
  }
  if (failed) process.exit(1);
  console.log(
    `kind-not-ranked self-test ok: ${cases.length} cases, catches decisions, permits disclosure`,
  );
  process.exit(0);
}

// ── the check ────────────────────────────────────────────────────────────────────────────────
const failures = [];
let scanned = 0;
for (const root of VALIDATOR_PATHS) {
  const files = existsSync(root) ? (statSync(root).isDirectory() ? walk(root) : [root]) : [];
  for (const file of files) {
    scanned += 1;
    const hits = offences(readFileSync(file, "utf8"));
    for (const hit of hits) failures.push({ file, hit });
  }
}

// A guard that silently scans nothing passes forever. If the paths move, say so loudly.
if (scanned === 0) {
  console.error("no validator-path files were found — VALIDATOR_PATHS has gone stale");
  process.exit(1);
}

if (failures.length > 0) {
  console.error("\n`kind` appears in the validator path, which ruling D50 forbids.\n");
  for (const { file, hit } of failures) console.error(`  ${file}\n    ${hit}\n`);
  console.error(
    "What a seller may sell is decided by money and mechanism — rate x slot >= floor, and the\n" +
      "auction's own T_min — never by whether the seller is a person or software. Boards, APIs\n" +
      "and UI may read kind freely; D50 says so and D54 segments the boards by it. This path\n" +
      "may not.\n\nKeeping it out is what made D53 free: humans went from an hour minimum to\n" +
      "fifteen minutes with no money-path change at all.\n",
  );
  process.exit(1);
}

console.log(`kind is absent from the validator path (D50) — ${scanned} files checked`);

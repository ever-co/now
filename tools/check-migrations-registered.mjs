#!/usr/bin/env node
// SPDX-License-Identifier: Apache-2.0
/**
 * Every migration file a crate owns must be registered in that crate's migration list.
 *
 * # The failure this exists to stop
 *
 * `crates/plugins/profiles/migrations/20260905160000_seller_access.sql` added three columns and
 * `store::card_row` selected one of them by name. The file was committed; the `Migration { … }`
 * entry that includes it was not. On an already-migrated database nothing happened, because the
 * columns were already there — so every developer's local Postgres, every reviewer's stack and
 * CI's warm database all behaved perfectly. On a database created after that commit, which is
 * what a fresh e2e run, a new clone and a deployment's first boot all are, every single
 * `PUT /v1/my/profile` answered:
 *
 *     503 upstream postgres: column "access_endpoint" does not exist
 *
 * The whole profile save, down, from a file nobody forgot to write and everybody forgot to list.
 *
 * # Why a directory listing and not a Rust test
 *
 * `include_str!` resolves at compile time and can only name files somebody named. A Rust test can
 * read the directory too — but it would have to be written once per crate, which is the same
 * "remember to add it" this checker exists to remove. One walk of `crates/` covers every crate
 * that has a `migrations/` directory today and every one that grows one tomorrow.
 *
 * # What it checks
 *
 *  1. Every `.sql` file under any `crates/**\/migrations/` is named by an `include_str!` in that
 *     crate's `src/`.
 *  2. Every `include_str!` pointing into a migrations directory names a file that exists — the
 *     other direction, which fails the build anyway, but fails it with a better message here.
 *  3. No two entries in one crate share a `version:` — the bookkeeping table's primary key is
 *     `(schema_name, version)`, so a duplicate silently skips one of them.
 *
 * `--self-test` proves the checker itself can fail, because a checker that can only pass is
 * indistinguishable from one that is not running.
 */

import { readdirSync, readFileSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const REPO = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const RED = "[31m";
const GREEN = "[32m";
const OFF = "[0m";

/** Every file under `dir` matching `predicate`, depth-first. Missing directory → empty. */
function walk(dir, predicate, out = []) {
  let entries;
  try {
    entries = readdirSync(dir, { withFileTypes: true });
  } catch {
    return out;
  }
  for (const entry of entries) {
    const full = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "target" || entry.name === "node_modules") continue;
      walk(full, predicate, out);
    } else if (predicate(full)) {
      out.push(full);
    }
  }
  return out;
}

/**
 * Every crate root under `crates/` that owns a `migrations/` directory.
 *
 * Found by looking for the directory rather than by parsing the workspace manifest: a crate that
 * has migrations and is not yet a workspace member is exactly the case where this is easiest to
 * get wrong, and it should still be checked.
 */
function cratesWithMigrations(root) {
  return walk(
    path.join(root, "crates"),
    (file) => path.basename(path.dirname(file)) === "migrations" && file.endsWith(".sql"),
  ).reduce((map, file) => {
    const crate = path.dirname(path.dirname(file));
    if (!map.has(crate)) map.set(crate, []);
    map.get(crate).push(file);
    return map;
  }, new Map());
}

/** Reports on one repository root. Returns the list of problems, empty when clean. */
export function check(root) {
  const problems = [];
  const crates = cratesWithMigrations(root);
  if (crates.size === 0) {
    // Refuse loudly rather than pass on an empty input: this checker finding no crates at all
    // means it is pointed at the wrong tree, and a silent zero is the same output as success.
    problems.push("no crate under crates/ has a migrations/ directory — is the path right?");
    return problems;
  }
  for (const [crate, files] of crates) {
    const sources = walk(path.join(crate, "src"), (file) => file.endsWith(".rs"));
    const text = sources.map((file) => readFileSync(file, "utf8")).join("\n");
    const included = new Set(
      [...text.matchAll(/include_str!\(\s*"([^"]*migrations\/[^"]+)"\s*\)/g)].map((m) =>
        path.basename(m[1]),
      ),
    );
    const rel = path.relative(root, crate).replaceAll("\\", "/");
    for (const file of files) {
      const name = path.basename(file);
      if (!included.has(name)) {
        problems.push(
          `${rel}: migrations/${name} exists but no include_str! in src/ names it — ` +
            "it will never be applied, and any code that assumes its schema fails on a fresh database",
        );
      }
    }
    const present = new Set(files.map((file) => path.basename(file)));
    for (const name of included) {
      if (!present.has(name)) {
        problems.push(`${rel}: src/ includes migrations/${name}, which does not exist`);
      }
    }
    // Duplicate versions within one crate's set. The underscores Rust allows in integer literals
    // are stripped so `20_260_905_160_000` and `20260905160000` compare equal.
    const seen = new Map();
    for (const match of text.matchAll(/version:\s*([0-9_]+)/g)) {
      const version = match[1].replaceAll("_", "");
      if (seen.has(version)) {
        problems.push(
          `${rel}: two migrations both declare version ${version} — ` +
            "ever_now_migrations is keyed (schema_name, version), so one of them silently never runs",
        );
      }
      seen.set(version, true);
    }
  }
  return problems;
}

if (process.argv.includes("--self-test")) {
  // A tree whose crate has a migrations file and a src/ that does not include it: the exact
  // shape of the defect. If this does not produce a problem, the checker is not checking.
  const { mkdtempSync, mkdirSync, writeFileSync } = await import("node:fs");
  const os = await import("node:os");
  const tmp = mkdtempSync(path.join(os.tmpdir(), "ever-now-migcheck-"));
  mkdirSync(path.join(tmp, "crates", "demo", "migrations"), { recursive: true });
  mkdirSync(path.join(tmp, "crates", "demo", "src"), { recursive: true });
  writeFileSync(path.join(tmp, "crates", "demo", "migrations", "20260101000000_a.sql"), "-- a\n");
  writeFileSync(path.join(tmp, "crates", "demo", "src", "lib.rs"), "// nothing includes it\n");
  const found = check(tmp);
  if (found.length === 0) {
    console.error(`${RED}self-test FAILED: an unregistered migration was not reported${OFF}`);
    process.exit(1);
  }
  // And the other half of the self-test: the same tree with the include present must be clean,
  // or the checker is simply always failing.
  writeFileSync(
    path.join(tmp, "crates", "demo", "src", "lib.rs"),
    'const M: &str = include_str!("../migrations/20260101000000_a.sql");\n',
  );
  const clean = check(tmp);
  if (clean.length !== 0) {
    console.error(`${RED}self-test FAILED: a registered migration was reported: ${clean}${OFF}`);
    process.exit(1);
  }
  console.log(`${GREEN}check-migrations-registered self-test passed${OFF}`);
  process.exit(0);
}

const problems = check(REPO);
if (problems.length > 0) {
  for (const problem of problems) console.error(`${RED}${problem}${OFF}`);
  process.exit(1);
}
console.log(`${GREEN}migrations: every migration file is registered in its crate's set${OFF}`);

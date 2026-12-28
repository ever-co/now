// SPDX-License-Identifier: Apache-2.0
/**
 * The reserved root-name list exists three times, and the three must be the same list.
 *
 * ## The hazard, stated by the code itself
 *
 * `crates/core/src/handle.rs` opens with it:
 *
 * > ⚠️ **Two deliberate copies of the RESERVED list exist and must move together with this one**
 *
 * and `serve.mjs` repeats the warning. The copies are not laziness — the SolidStart router cannot
 * call Rust, and `serve.mjs` is plain Node and cannot import TypeScript — and without this test nothing
 * checks that they agree. "Must move together" would be an instruction to a human reading one of the
 * three files.
 *
 * ## Why drift is silent, and which direction hurts
 *
 * A name in Rust but not in the web copies: the API refuses to let anybody claim it, and the web
 * layer treats the URL as a seller page that will never exist — a permanent 404 where a real page
 * was supposed to ship, discovered by a visitor.
 *
 * A name in the web copies but not in Rust: a seller CAN claim it, their handle is accepted and
 * their dashboard tells them to share `now.ever.co/{handle}` — and both web surfaces refuse to render
 * them, because each thinks the name is a page. They paid for a handle that shows nothing.
 *
 * Neither throws. Neither logs. Both are found by a person, which is the worst way to find them.
 *
 * ## Reading, never writing
 *
 * The Rust file is parsed as text — the same shape as `dashboard-payout-countries.test.ts` reading
 * `config.rs` and `anchors.contrast.test.ts` reading `app.css`. `serve.mjs` is parsed rather than
 * imported because importing it starts an HTTP server.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { RESERVED_ROOT_NAMES } from "./reserved";

const HERE = dirname(fileURLToPath(import.meta.url));
const HANDLE_RS = join(HERE, "..", "..", "..", "crates", "core", "src", "handle.rs");
const SERVE_MJS = join(HERE, "..", "serve.mjs");

/**
 * The string literals inside one array/set literal, in order.
 *
 * `start` is matched literally and the slice ends at the first `];` or `]);` that follows, so a
 * later list in the same file cannot be swept in. Lines beginning with a comment marker are
 * dropped before the literals are read — the lists are heavily commented, and a slug mentioned in
 * prose is not an entry.
 */
function literals(source: string, start: string, end: string): string[] {
  const from = source.indexOf(start);
  if (from < 0) throw new Error(`could not find "${start}"`);
  const to = source.indexOf(end, from);
  if (to < 0) throw new Error(`could not find the end of "${start}"`);
  return source
    .slice(from + start.length, to)
    .split("\n")
    .filter((line) => !line.trimStart().startsWith("//"))
    .flatMap((line) => [...line.matchAll(/"([^"]+)"/g)].map((match) => match[1] ?? ""));
}

describe("the three copies of the reserved root-name list", () => {
  const rust = literals(readFileSync(HANDLE_RS, "utf8"), "const RESERVED: &[&str] = &[", "];");
  const node = literals(readFileSync(SERVE_MJS, "utf8"), "const RESERVED = new Set([", "]);");

  it("really did read three populated lists", () => {
    // The control. Every comparison below passes trivially between two empty arrays, and a moved
    // or renamed file is exactly how they would come to be empty.
    expect(rust.length, "handle.rs parsed to nothing").toBeGreaterThan(100);
    expect(node.length, "serve.mjs parsed to nothing").toBeGreaterThan(100);
    expect(RESERVED_ROOT_NAMES.length).toBeGreaterThan(100);
    // And a name every copy holds, so the parse is of the right list.
    for (const list of [rust, node, [...RESERVED_ROOT_NAMES]]) expect(list).toContain("today");
  });

  it("holds exactly the same names in Rust and in the router's TypeScript", () => {
    // Compared as sets, for two reasons. The ORDER is not load-bearing — all three lists are
    // membership tests — and demanding the same order would fail on a harmless re-grouping and
    // teach people to ignore this test. And the Rust list carries one duplicate
    // (`activate`, entered twice), which changes no behaviour and is not this test's to delete:
    // releasing or editing a reserved slug is a ruling, not a file edit (D84 §b).
    expect(new Set(RESERVED_ROOT_NAMES)).toEqual(new Set(rust));
  });

  it("holds exactly the same names in Rust and in the production server", () => {
    expect(new Set(node)).toEqual(new Set(rust));
  });

  it("reserves the static segment each shipped sitemap route stands on", () => {
    // The reservation-first regime (D84 §b, and `handle.rs`'s own note): a static route enters the
    // list BEFORE it ships. `sitemap` alone does not cover `/sitemap-profiles/{n}.xml` — handles
    // may contain hyphens, so `sitemap-profiles` is a well-formed claimable name, and a seller
    // holding it would own `now.ever.co/sitemap-profiles` with the machine files one segment below.
    for (const name of ["sitemap", "sitemap-profiles", "daily", "tag", "tags"]) {
      expect(new Set(rust), `${name} is a shipped route segment and must be reserved`).toContain(
        name,
      );
    }
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * The generated half of the client is the router's surface — all of it, and nothing it does not
 * mount.
 *
 * Two links hold it: `crates/api/tests/openapi.rs` holds `openapi.json` level with the router's own
 * table, and this file holds `src/generated.ts` level with `openapi.json`. Each check carries a
 * control, because "the lists are equal" is also true of two empty lists.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

import { generate, OUTPUT, SNAPSHOT } from "../../../../tools/sdk/generate.mjs";
import { OPERATIONS } from "../src/index.ts";

const snapshot = () => JSON.parse(readFileSync(SNAPSHOT, "utf8"));

test("the committed generated.ts is exactly what the snapshot generates", () => {
  assert.equal(
    readFileSync(OUTPUT, "utf8"),
    generate(snapshot()),
    "src/generated.ts is stale — run: node tools/sdk/generate.mjs",
  );
});

test("two generations are byte-identical, LF-only and newline-terminated (spec 020 FR-060)", () => {
  const first = generate(snapshot());
  assert.equal(first, generate(snapshot()));
  assert.ok(!first.includes("\r"), "a carriage return would make the output depend on the machine");
  assert.ok(first.endsWith("\n"));
});

test("every operation in the document is callable, and nothing else is", () => {
  const document = snapshot();
  const expected: string[] = [];
  for (const [path, item] of Object.entries(document.paths)) {
    for (const method of Object.keys(item as object))
      expected.push(`${method.toUpperCase()} ${path}`);
  }
  assert.deepEqual(Object.keys(OPERATIONS).sort(), expected.sort());

  // THE CONTROL: routes this file knows exist are among them, and there are many — so the equality
  // above is the router's surface agreeing with itself, not two empty lists.
  for (const known of ["GET /v1/profiles/{handle}/share-kit", "POST /mcp", "GET /v1/events"]) {
    assert.ok(known in OPERATIONS, `${known} is missing from the generated surface`);
  }
  assert.ok(expected.length > 60, `only ${expected.length} operations — did the snapshot empty?`);
});

test("the generator reads the document: a route added there appears here", () => {
  const document = snapshot();
  document.paths["/v1/doctored"] = {
    get: { summary: "A route that does not exist.", "x-ever-now-auth": "none" },
  };
  const doctored = generate(document);
  assert.ok(doctored.includes('"GET /v1/doctored"'));
  assert.notEqual(doctored, generate(snapshot()));
});

test("the generator refuses a document it cannot honestly generate from", () => {
  assert.throws(() => generate({}), /no `paths`/);
  assert.throws(
    () => generate({ paths: {}, "x-ever-now-schemas": { described: false } }),
    /no operations/,
  );
  // The day the document starts describing bodies, a generator that ignored them would ship an
  // untyped client while the document promised a typed one.
  const typed = snapshot();
  typed["x-ever-now-schemas"] = { ...typed["x-ever-now-schemas"], described: true };
  assert.throws(() => generate(typed), /teach tools\/sdk\/generate\.mjs/);
});

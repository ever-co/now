// SPDX-License-Identifier: Apache-2.0
// The roster files under deploy/rosters (spec 045) against the JSON Schema an editor and a reviewer
// read. `cargo test` cannot hold this: the schema is a second description of the file, and it must
// agree with every committed roster. The import's own rules run in `crates/api/src/roster.rs`'s
// tests.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import path from "node:path";
import test from "node:test";

const require = createRequire(import.meta.url);
const Ajv2020 = require("ajv/dist/2020").default;

const REPO = path.resolve(import.meta.dirname, "../..");
const ROSTERS = path.join(REPO, "deploy/rosters");
const schema = JSON.parse(readFileSync(path.join(ROSTERS, "roster.schema.json"), "utf8"));
const validate = new Ajv2020({ allErrors: true, strict: true }).compile(schema);
const rosterFiles = readdirSync(ROSTERS).filter(
  (name) => name.endsWith(".json") && name !== "roster.schema.json",
);

/** The links a run writes: every link with no group, and those whose group the roster lists. */
function publishedLinks(roster) {
  const listed = new Set(roster.link_groups ?? []);
  return roster.sellers.flatMap((seller) =>
    (seller.links ?? [])
      .filter((link) => !link.group || listed.has(link.group))
      .map((link) => link.url),
  );
}

test("there is a roster to check", () => {
  assert.ok(rosterFiles.includes("example.json"), `found ${rosterFiles.join(", ")}`);
});

for (const name of rosterFiles) {
  test(`${name} matches roster.schema.json`, () => {
    const roster = JSON.parse(readFileSync(path.join(ROSTERS, name), "utf8"));
    assert.equal(validate(roster), true, JSON.stringify(validate.errors, null, 2));
    assert.equal(roster.ops, undefined, "no environment's Ever Ops is committed");
    // The provider's page is not a seller's: no row may hold its handle.
    assert.ok(roster.sellers.every((seller) => seller.handle !== roster.workspace.handle));
  });
}

test("a grouped link is written only once its group is listed", () => {
  const roster = JSON.parse(readFileSync(path.join(ROSTERS, "example.json"), "utf8"));
  assert.deepEqual(roster.link_groups, []);
  const published = publishedLinks(roster);
  assert.ok(published.length >= roster.sellers.length);
  assert.deepEqual(
    published.filter((url) => url.startsWith("https://profiles.northwind.example/")),
    [],
  );
  // The control: the same roster with the group listed gains one link per seller.
  const withGroup = publishedLinks({ ...roster, link_groups: ["northwind-profiles"] });
  assert.equal(withGroup.length - published.length, roster.sellers.length);
});

test("the schema refuses what the import refuses (the control)", () => {
  const roster = JSON.parse(readFileSync(path.join(ROSTERS, "example.json"), "utf8"));
  assert.equal(validate(roster), true);
  const broken = [
    (r) => {
      r.sellers[0].verified = true;
    },
    (r) => {
      r.sellers[0].handle = "A";
    },
    (r) => {
      r.sellers[0].kind = "robot";
    },
    (r) => {
      r.sellers[0].listing.hourly_rate_minor = 0;
    },
    (r) => {
      r.sellers[0].avatar_url = "http://northwind.example/a.png";
    },
    (r) => {
      r.version = 2;
    },
    (r) => {
      delete r.workspace;
    },
  ];
  for (const breakIt of broken) {
    const copy = structuredClone(roster);
    breakIt(copy);
    assert.equal(validate(copy), false, breakIt.toString());
  }
});

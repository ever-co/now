// SPDX-License-Identifier: Apache-2.0
/**
 * The Node half of FR-078's cross-runtime normalisation, driven by the shared fixture.
 *
 * ## What this adds that `site-origin.test.ts` does not
 *
 * That file is thorough about the Node implementation and says nothing about the Rust one — and
 * FR-078 is a sentence about BOTH: *"both runtimes MUST apply the same checked normalization
 * vectors and bind the same configuration digest"*. Two suites that each own their own table
 * satisfy that only by coincidence, and the coincidence lasts until somebody edits one table.
 *
 * `tests/fixtures/origin-vectors.json` is owned by neither language. This suite and
 * `crates/core/tests/origin_vectors.rs` read the same file, assert the same origins, the same
 * error sentences and the same digests, and both assert the counts they consumed — so a vector
 * added there has to be satisfied twice, and a fixture that lost its entries fails rather than
 * passing with nothing to do.
 *
 * The digest half: FR-078 asks the two runtimes to "bind
 * the same configuration digest", and both compute one. It is the first 16
 * hex characters of the SHA-256 of the NORMALISED origin, so two processes that resolved the same
 * deployment print the same marker and two that did not are visibly different at a glance.
 *
 * ## Why it lives in the SSR project
 *
 * `node:crypto` and `node:fs`. The digest is deliberately NOT in `site-origin.mjs`: that module is
 * bundled for the browser, and a `node:crypto` import at its top would take the client build down.
 * The boot-time digest belongs to the server, so it lives in `origin-digest.mjs` beside
 * `serve.mjs`, which is the only place that prints it.
 */

import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it } from "vitest";

import { originDigest } from "../origin-digest.mjs";
import { DEFAULT_ORIGIN, normaliseOrigin, ORIGIN_VAR } from "./site-origin";

type Accepted = { why: string; raw: string; origin: string; digest: string };
type Refused = { why: string; raw: string; error: string };
type Vectors = {
  var: string;
  default_origin: string;
  accepted: Accepted[];
  refused: Refused[];
};

const VECTORS: Vectors = JSON.parse(
  readFileSync(
    fileURLToPath(new URL("../../../tests/fixtures/origin-vectors.json", import.meta.url)),
    "utf8",
  ),
);

describe("the shared origin vectors", () => {
  it("describe the variable this module actually reads", () => {
    expect(VECTORS.var).toBe(ORIGIN_VAR);
    expect(VECTORS.default_origin).toBe(DEFAULT_ORIGIN);
  });

  it("were all read — a suite with nothing to judge is not a passing suite", () => {
    expect(VECTORS.accepted.length).toBeGreaterThanOrEqual(7);
    expect(VECTORS.refused.length).toBeGreaterThanOrEqual(9);
  });

  it.each(VECTORS.accepted)("accepts $raw — $why", ({ raw, origin, digest }) => {
    expect(normaliseOrigin(raw)).toEqual({ origin });
    // The digest is over the NORMALISED form, so a trailing slash and a bare host agree — and the
    // value is the one `crates/core/tests/origin_vectors.rs` asserts against the same fixture.
    expect(originDigest(origin)).toBe(digest);
  });

  it.each(VECTORS.refused)("refuses $raw — $why", ({ raw, error }) => {
    // The exact sentence, not merely a rejection: an operator reading a boot log has to be told
    // which rule they broke, and two runtimes naming different rules for one value is the drift
    // this fixture exists to catch.
    expect(normaliseOrigin(raw)).toEqual({ error });
  });

  it("CONTROL: the validator does not refuse everything", () => {
    // Every refusal above would also pass against a validator that said no to all input — and
    // such a validator takes the web server down at module load, because `serve.mjs` throws on a
    // malformed value at boot.
    const production = VECTORS.accepted.find((v) => v.origin === "https://now.ever.co");
    expect(production, "the production origin is a vector").toBeDefined();
    expect(normaliseOrigin(production?.raw ?? "")).toEqual({ origin: "https://now.ever.co" });
  });

  it("gives two different deployments two different digests", () => {
    const digests = new Set(VECTORS.accepted.map((vector) => vector.digest));
    // Five distinct origins across seven vectors: the two duplicate digests are the
    // trailing-slash and whitespace forms of production, which are the same deployment.
    expect(digests.size).toBe(new Set(VECTORS.accepted.map((v) => v.origin)).size);
  });
});

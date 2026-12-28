// SPDX-License-Identifier: Apache-2.0
/**
 * The desk's country picker and the rail's default must not drift apart.
 *
 * ## Why a test and not a comment
 *
 * `PAYOUT_COUNTRIES` is a TypeScript copy of `default_payout_countries()` in
 * `crates/plugins/payments-stripe/src/config.rs`. A copy is a thing that goes stale, and this one
 * goes stale silently in the direction that hurts most: if the rail gains a region and the picker
 * does not, a seller in that country opens the payout desk, cannot find where they live in the
 * menu, and reasonably concludes Ever Now does not pay out to them. Nothing errors. Nothing is
 * logged. They just leave.
 *
 * So the Rust file is READ — never written — and the two lists are compared. This is the same
 * shape as `anchors.contrast.test.ts` reading `app.css`: the truth lives where the behaviour
 * lives, and the test goes and looks at it rather than holding a second copy of the answer.
 *
 * ## What this does NOT claim
 *
 * That the picker is authoritative. It is not, and `payout-countries.ts` says so: a deployment
 * may override the list per entity, and the API refuses an unsupported country with the rail's
 * own sentence. This test only holds the two DEFAULTS together.
 */

import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

import { describe, expect, it } from "vitest";

import { PAYOUT_COUNTRIES } from "./dashboard/payout-countries";

const HERE = dirname(fileURLToPath(import.meta.url));
const CONFIG_RS = join(
  HERE,
  "..",
  "..",
  "..",
  "crates",
  "plugins",
  "payments-stripe",
  "src",
  "config.rs",
);

/**
 * The codes inside `default_payout_countries()`, read out of the Rust source.
 *
 * Deliberately scoped to that function's body rather than grepping the whole file for
 * two-letter strings — `config.rs` contains plenty of other short quoted strings, and a looser
 * parse would silently widen the expected set until it matched anything.
 */
function railDefaultCountries(): string[] {
  const source = readFileSync(CONFIG_RS, "utf8");
  const start = source.indexOf("fn default_payout_countries()");
  if (start === -1) {
    throw new Error(
      "default_payout_countries() is no longer in config.rs — this test cannot compare what it " +
        "cannot find, and passing silently is exactly the failure it exists to prevent",
    );
  }
  const open = source.indexOf("[", start);
  const close = source.indexOf("]", open);
  if (open === -1 || close === -1) {
    throw new Error("could not find the country array inside default_payout_countries()");
  }
  return [...source.slice(open, close).matchAll(/"([A-Z]{2})"/g)].map((match) => match[1] ?? "");
}

describe("the payout country picker", () => {
  it("offers exactly the rail's default regions", () => {
    const rail = railDefaultCountries().sort();
    const picker = PAYOUT_COUNTRIES.map((country) => country.code).sort();

    // The control: if the parse above ever returns nothing, every comparison below would pass by
    // comparing two empty sets. 33 at the time of writing; asserted as "plenty" rather than an
    // exact count so adding a region is not a two-file change.
    expect(rail.length, "read no countries out of config.rs").toBeGreaterThan(20);

    expect(picker).toEqual(rail);
  });

  it("names every country it offers", () => {
    for (const country of PAYOUT_COUNTRIES) {
      expect(country.name.trim().length, `${country.code} has no name`).toBeGreaterThan(0);
      // A code rendered as its own label ("DE") is the thing this list exists to avoid.
      expect(country.name).not.toBe(country.code);
    }
  });

  it("lists each country once", () => {
    const codes = PAYOUT_COUNTRIES.map((country) => country.code);
    expect(new Set(codes).size).toBe(codes.length);
  });

  it("is ordered by name, so the menu reads alphabetically to the person using it", () => {
    const names = PAYOUT_COUNTRIES.map((country) => country.name);
    expect(names).toEqual([...names].sort((a, b) => a.localeCompare(b, "en")));
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * The root-namespace regime (pages-and-ia.md): the handle shape and the reserved
 * predicate that together decide what may live at `now.ever.co/<name>`.
 *
 * These are unit tests over the predicate. Like `routes-runtime.test.ts`, they are necessary but
 * not sufficient — a correct predicate nobody consults would pass them all. That the route and
 * the production server actually ask it is held by `e2e/root-handles.spec.ts` against real
 * responses.
 */
import { describe, expect, it } from "vitest";

import { HANDLE, isReservedHandle, RESERVED_ROOT_NAMES } from "./reserved";

describe("the handle shape", () => {
  it("accepts real handles", () => {
    for (const handle of ["maya-chen-4821", "abc", "a00", "e2e-buy-m1x2y3z4-q9w8e7"]) {
      expect(HANDLE.test(handle), `${handle} must be a valid handle`).toBe(true);
    }
  });

  it("rejects everything outside lowercase-ascii, letter-first, 3-30 chars", () => {
    for (const name of [
      "ab", // too short (C2 territory anyway)
      "1abc", // digit first
      "-abc", // hyphen first
      "UPPER", // case
      "maya_chen", // underscore
      "llms.txt", // dot — file names are not handles
      "maya chen", // space
      "a".repeat(31), // too long
      "", // empty
    ]) {
      expect(HANDLE.test(name), `${name || "(empty)"} must fail the shape`).toBe(false);
    }
  });
});

describe("isReservedHandle", () => {
  it("lets a valid handle through", () => {
    expect(isReservedHandle("maya-chen-4821")).toBe(false);
  });

  it("reserves the proxied badge namespace before a seller can claim it", () => {
    expect(isReservedHandle("badge")).toBe(true);
  });

  it("reserves the page with everyone for hire", () => {
    expect(isReservedHandle("hire")).toBe(true);
    // The control: a name that only starts like it is a seller's to claim.
    expect(isReservedHandle("hired-gun")).toBe(false);
  });

  /**
   * C2: every 1–2 character string is reserved — the premium-handle option is kept open at zero
   * cost. Exhaustive over length 1 and sampled over length 2, including strings the shape would
   * otherwise also reject, so the rule holds independently of the regex.
   */
  it("reserves every string of length ≤ 2", () => {
    expect(isReservedHandle("")).toBe(true);
    for (let c = 0; c < 128; c++) {
      const one = String.fromCharCode(c);
      expect(isReservedHandle(one), `1-char ${JSON.stringify(one)} must be reserved`).toBe(true);
    }
    for (const two of ["ab", "a1", "zz", "t", "og", "v1", "rt", "-a", "..", "  "]) {
      expect(isReservedHandle(two), `${JSON.stringify(two)} must be reserved`).toBe(true);
    }
  });

  it("reserves every current and planned top-level route", () => {
    for (const name of RESERVED_ROOT_NAMES) {
      expect(isReservedHandle(name), `${name} must be reserved`).toBe(true);
    }
    // The two the boards depend on, pinned by name so a table edit cannot silently drop them.
    expect(isReservedHandle("tag")).toBe(true);
    expect(isReservedHandle("today")).toBe(true);
  });

  /**
   * Feature 025: the header and footer pages entered the table before they shipped (the
   * reservation-first regime). Pinned by name, like `tag` and `today`,
   * because a seller called "pricing" would shadow a page every visitor is sent to.
   */
  it("reserves the market's header, footer and legal pages", () => {
    for (const name of [
      "sell",
      "buy",
      "pricing",
      "manifesto",
      "start",
      "cookies",
      "dpa",
      "subprocessors",
      "security",
      "legal",
      "terms",
      "market",
      "labs",
    ]) {
      expect(isReservedHandle(name), `${name} must be reserved`).toBe(true);
    }
  });

  it("reserves anything failing the handle shape", () => {
    for (const name of ["UPPER", "maya_chen", "sitemap.xml", "a".repeat(31), "héllo"]) {
      expect(isReservedHandle(name), `${name} must be reserved`).toBe(true);
    }
  });

  /**
   * The company's own name and its products' are pages-to-be, never a seller's. `ever-tech` is the
   * control and the reason for it: a provider's page handle, claimed for its workspace by the
   * roster import, which a reserved name would stop the router from ever rendering.
   */
  it("reserves the company's name and its products', and leaves a provider's page handle alone", () => {
    for (const name of [
      "ever",
      "ever-co",
      "ever-works",
      "ever-teams",
      "ever-pay",
      "ever-one",
      "ever-fire",
      "ever-zero",
      "ever-labs",
      "ever-now",
      "ever-ops",
    ]) {
      expect(isReservedHandle(name), `${name} must be reserved`).toBe(true);
    }
    for (const name of ["ever-tech", "everest-guides", "forever-young"]) {
      expect(isReservedHandle(name), `${name} must stay a seller's or a provider's`).toBe(false);
    }
  });

  /**
   * The table itself stays meaningful: no duplicates (a doubled entry usually means a rename
   * left the old name behind by accident, not on purpose — removing names needs a ruling).
   */
  it("keeps the reserved table duplicate-free", () => {
    expect(new Set(RESERVED_ROOT_NAMES).size).toBe(RESERVED_ROOT_NAMES.length);
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the meta-surface formatting helpers (`src/meta-format.ts`).
 *
 * These are the two functions where a quiet bug becomes a public defect: one unescaped ampersand
 * invalidates an entire sitemap file, and a wrong hours figure is a false statement on the
 * transparency page. Pure functions, so the tests are direct input/output assertions.
 */

import { describe, expect, it } from "vitest";
import { escapeXml, hoursDelivered } from "./meta-format";

describe("escapeXml", () => {
  it("passes a clean tag slug through unchanged", () => {
    // The control for the escaping assertions below: proves the helper is not mangling the
    // ordinary case, so a passing "escapes X" test means X specifically was handled.
    expect(escapeXml("rust-async-help")).toBe("rust-async-help");
  });

  it("escapes the ampersand — the one that actually appears in tag-like data", () => {
    expect(escapeXml("food&drink")).toBe("food&amp;drink");
  });

  it("escapes all five XML-special characters", () => {
    expect(escapeXml(`<a href="x?a=1&b='2'">`)).toBe(
      "&lt;a href=&quot;x?a=1&amp;b=&apos;2&apos;&quot;&gt;",
    );
  });

  it("escapes ampersands FIRST, so prior entities are not double-decoded", () => {
    // "&lt;" as input data must come out as the literal four characters, not survive as an
    // entity — otherwise attacker-shaped input could smuggle markup through the escaper.
    expect(escapeXml("&lt;")).toBe("&amp;lt;");
  });
});

describe("hoursDelivered", () => {
  it("renders zero as 0.0, not an empty or missing figure", () => {
    // Day 0 of radical transparency IS mostly zeroes; they must read as honest zeroes.
    expect(hoursDelivered(0)).toBe("0.0");
  });

  it("renders exactly one hour", () => {
    expect(hoursDelivered(3600)).toBe("1.0");
  });

  it("keeps the half hour a whole-hours display would erase", () => {
    expect(hoursDelivered(5400)).toBe("1.5");
  });

  it("rounds, not truncates: 3,599 seconds is 1.0 hours", () => {
    expect(hoursDelivered(3599)).toBe("1.0");
  });

  it("keeps a sub-tenth remainder visible once it reaches a tenth", () => {
    expect(hoursDelivered(360)).toBe("0.1");
  });

  it("groups large figures the way every other number on the page is grouped", () => {
    expect(hoursDelivered(3_600_000)).toBe("1,000.0");
  });
});

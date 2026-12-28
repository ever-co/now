// SPDX-License-Identifier: Apache-2.0
/**
 * The desk's refusals are sentences. They arrive wrapped in RFC 9457, and this unwraps
 * them.
 *
 * `problem::problem_json` sits over the whole router. `staff.ts` passes refusals through
 * verbatim on purpose — the API writes them for the person who will read them, "you do not hold
 * that capability", "a rejection must carry a reason" — so without unwrapping, an operator who tried something
 * they are not entitled to would get the enum and the envelope instead of the sentence.
 *
 * These are the same cases the web twin holds (`apps/web/src/refusal-text.test.ts`), deliberately:
 * the two implementations are duplicated because `apps/admin` shares no code with `apps/web`, so
 * the tests are duplicated too and a drift shows up as a failure on one side rather than as
 * nothing at all.
 */
import { describe, expect, it } from "vitest";

import { refusalText } from "./server/refusal-text";

/** A real staff refusal, in the shape the layer now sends it. */
const FORBIDDEN = JSON.stringify({
  code: "forbidden",
  detail: "forbidden: you do not hold that capability",
  status: 403,
  title: "Forbidden",
  type: "about:blank",
  "x-ever-now-problem-types": false,
});

describe("refusalText, on the staff desk", () => {
  it("renders the sentence and none of the envelope", () => {
    const said = refusalText(FORBIDDEN, 403);
    expect(said).toBe("you do not hold that capability");
    // Field by field: each is a separate way for the wrapper to leak, and asserting only that the
    // sentence is PRESENT stays green on a blob that contains it.
    expect(said).not.toContain('"code"');
    expect(said).not.toContain('"status"');
    expect(said).not.toContain("about:blank");
    expect(said).not.toContain("x-ever-now-problem-types");
    expect(said).not.toMatch(/[{}]/);
  });

  it("drops the EverNowError prefix, which is an enum variant and not for a reader", () => {
    expect(refusalText(FORBIDDEN, 403)).not.toMatch(/^forbidden: /);
    expect(
      refusalText(
        JSON.stringify({ code: "invalid", detail: "invalid: a rejection must carry a reason" }),
        422,
      ),
    ).toBe("a rejection must carry a reason");
  });

  it("leaves a bare sentence alone — the control for the unwrapping above", () => {
    // A refusal that did not go through the layer must read exactly as it did before. If the
    // implementation stripped indiscriminately, this would fail.
    expect(refusalText("that capability is inert in this deployment", 409)).toBe(
      "that capability is inert in this deployment",
    );
    expect(refusalText("  trimmed  ", 400)).toBe("trimmed");
  });

  it("falls back when there is no sentence to show", () => {
    expect(refusalText("", 502)).toContain("error 502");
    expect(refusalText(JSON.stringify({ status: 400, title: "Bad Request" }), 400)).toContain(
      "error 400",
    );
    expect(refusalText(JSON.stringify({ status: 400, title: "Bad Request" }), 400)).not.toContain(
      "{",
    );
    // Machine-shaped but not an object: rendering these would put the word "null" in front of an
    // operator. Parsed, so not prose — the fallback is the honest answer.
    expect(refusalText("null", 500)).toContain("error 500");
    expect(refusalText("[1,2,3]", 500)).toContain("error 500");
  });

  it("does not turn a malformed body into a crash", () => {
    expect(() => refusalText("{truncated", 500)).not.toThrow();
    expect(refusalText("{truncated", 500)).toBe("{truncated");
  });
});

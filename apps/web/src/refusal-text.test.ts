// SPDX-License-Identifier: Apache-2.0
/**
 * The API's refusal is a sentence. It arrives wrapped in RFC 9457, and this unwraps it.
 *
 * `problem::problem_json` is an axum layer over the WHOLE router, so every 4xx/5xx text body is a
 * problem document. A client that does `await response.text()` and puts the result straight into
 * visitor-facing copy renders every refusal like this, inside a red box, under the button the
 * reader had just pressed:
 *
 *     {"code":"invalid","detail":"invalid: the slot has not ended yet (it ends at …) — time that
 *      has not happened cannot be confirmed …","status":409,"title":"Conflict",
 *      "type":"about:blank","x-ever-now-problem-types":false}
 *
 * The sentence is never lost — the layer keeps `detail` intact and lifts the leading token into
 * `code` — so this is an unwrapping problem, not a copywriting one. `signedCall`'s docstring says
 * refusals are surfaced VERBATIM *because the API writes its errors for people*, and that intent
 * holds only if the bytes on the wire are unwrapped.
 *
 * These tests catch a client that stops unwrapping, and they are written against the real
 * envelope rather than a guess at it: `code` + `detail` + `status` + `title` + `type` +
 * `x-ever-now-problem-types`, with `detail` carrying the `invalid: `/`not found: ` prefix that
 * `EverNowError`'s `Display` writes (crates/core/src/error.rs) and `code` carrying the same token.
 */
import { describe, expect, it } from "vitest";

import { refusalText } from "./server/refusal-text";

/** The exact document the API sends today. */
const SLOT_NOT_ENDED = JSON.stringify({
  code: "invalid",
  detail:
    "invalid: the slot has not ended yet (it ends at 2026-09-14 20:26:50.228072 +00:00:00). Time that has not happened cannot be confirmed, and confirming it would release the seller's money and spend your right to refuse in one step",
  status: 409,
  title: "Conflict",
  type: "about:blank",
  "x-ever-now-problem-types": false,
});

describe("refusalText", () => {
  it("renders the SENTENCE, and none of the envelope", () => {
    const said = refusalText(SLOT_NOT_ENDED, 409);

    // The half that matters to a reader.
    expect(said).toContain("the slot has not ended yet");
    expect(said).toContain("Time that has not happened cannot be confirmed");

    // …and the half that must never reach one. Asserted field by field rather than as one
    // "looks like JSON" check, because each of these is a separate way for the envelope to leak.
    expect(said).not.toContain('"code"');
    expect(said).not.toContain('"status"');
    expect(said).not.toContain('"title"');
    expect(said).not.toContain("about:blank");
    expect(said).not.toContain("x-ever-now-problem-types");
    expect(said).not.toContain("{");
    expect(said).not.toContain("}");
  });

  it("drops the EverNowError prefix, because `code` already carries it", () => {
    // `Display` for EverNowError::Invalid writes "invalid: {0}" and the layer lifts that token into
    // `code` while leaving `detail` "exactly as it was, token and all". Showing both would print
    // the token twice; showing the token to a reader at all is showing them an enum variant.
    expect(refusalText(SLOT_NOT_ENDED, 409)).not.toMatch(/^invalid: /);
    expect(
      refusalText(JSON.stringify({ code: "not_found", detail: "not found: no such handle" }), 404),
    ).toBe("not found: no such handle");
  });

  it("leaves a bare sentence alone — verbatim is still the rule when it arrives verbatim", () => {
    // Not every refusal goes through the layer, and one that does not must be untouched. This is
    // the control for the unwrapping above: if it stripped indiscriminately this would fail.
    expect(refusalText("write something first: an empty message is not sent", 422)).toBe(
      "write something first: an empty message is not sent",
    );
    expect(refusalText("  the handle is taken  ", 409)).toBe("the handle is taken");
  });

  it("falls back to the written fallback when there is no sentence to show", () => {
    // An empty body, and a document with no `detail`, are the same thing to a reader: the API
    // refused and said nothing usable. Rendering `{}` would be the original defect in miniature.
    expect(refusalText("", 502)).toContain("error 502");
    expect(refusalText("   ", 502)).toContain("error 502");
    expect(refusalText(JSON.stringify({ status: 400, title: "Bad Request" }), 400)).toContain(
      "error 400",
    );
    expect(refusalText(JSON.stringify({ status: 400, title: "Bad Request" }), 400)).not.toContain(
      "{",
    );
  });

  it("does not turn a malformed body into a crash", () => {
    // A truncated or non-JSON body must degrade to showing it, not throw inside a form handler.
    expect(() => refusalText("{not json", 500)).not.toThrow();
    expect(refusalText("{not json", 500)).toBe("{not json");
    expect(refusalText("null", 500)).toContain("error 500");
    expect(refusalText("[1,2,3]", 500)).toContain("error 500");
  });
});

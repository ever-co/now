// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the relay thread's one decision (`src/dashboard/relay.ts`).
 *
 * The property is a NEGATIVE one and it is the same one D86 consequence 1 names: a message names a
 * SIDE, never an account id. The wire type has no id to show, which is the real defence; this is
 * the assertion that the render step does not go looking for one anyway.
 */
import { describe, expect, it } from "vitest";

import { relayAuthor } from "./dashboard/relay";
import type { RelayMessage } from "./server/my";

function message(parts: Partial<RelayMessage> = {}): RelayMessage {
  const base: RelayMessage = {
    id: "01MSG",
    from: "buyer",
    body: "the call dropped",
    sent_at: "2026-09-04T12:00:00Z",
    mine: false,
  };
  return { ...base, ...parts };
}

describe("relayAuthor", () => {
  it("names the reader's own message as theirs", () => {
    expect(relayAuthor(message({ mine: true }))).toBe("You");
    // `mine` wins over the side: a seller reading their own message sees "You", not "The seller".
    expect(relayAuthor(message({ mine: true, from: "seller" }))).toBe("You");
  });

  it("names the other party by their side", () => {
    expect(relayAuthor(message({ from: "buyer" }))).toBe("The buyer");
    expect(relayAuthor(message({ from: "seller" }))).toBe("The seller");
  });

  /**
   * D86 consequence 1, as an assertion: nothing this function returns is an identifier.
   *
   * The absence is checked against a message whose every OTHER field is an id-shaped string, so a
   * function that reached for `id` — or that fell back to it for an unrecognised side — fails here
   * rather than in review.
   */
  it("never returns anything derived from an identifier", () => {
    const ulid = "01JQZX9V8N7K6M5P4R3T2S1A0B";
    const authors = [
      relayAuthor(message({ id: ulid, from: ulid, mine: false })),
      relayAuthor(message({ id: ulid, from: "buyer", mine: false })),
      relayAuthor(message({ id: ulid, from: "seller", mine: true })),
    ];
    for (const author of authors) {
      expect(author).not.toContain(ulid);
      // **The control for the absence**: it returned a real name every time, so the `not.toContain`
      // above is a decision rather than an empty string satisfying it.
      expect(["You", "The buyer", "The seller"]).toContain(author);
    }
  });
});

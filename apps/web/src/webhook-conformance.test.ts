// SPDX-License-Identifier: Apache-2.0
/**
 * The shared webhook vectors, verified by somebody else's library (spec 033 acceptance A7).
 *
 * `contracts/developer/sdk-conformance.json` is signed by the Rust signer (`sign.rs` asserts it
 * signs every vector) and verified by our TypeScript client (`packages/runtime/api-client`). Both are
 * our code agreeing with our code. This holds every Ever Now-shaped vector — the version 2 body among
 * them — to `standardwebhooks`, the specification's own reference implementation, the library an
 * integrator would reach for: each verifies as written, and each refuses with one byte changed.
 * `e2e/webhooks.spec.ts` does the same over a real delivery from the worker.
 *
 * The library checks the timestamp against the clock, so the clock is set to each vector's own
 * moment; the tolerance itself is the library's, untouched.
 */
import { readFileSync } from "node:fs";
import { join } from "node:path";

import { Webhook } from "standardwebhooks";
import { afterEach, describe, expect, it, vi } from "vitest";

type Vector = {
  readonly name: string;
  readonly secret: string;
  readonly id: string;
  readonly timestamp: number;
  readonly payload: string;
  readonly signature: string;
};

const vectors: Vector[] = JSON.parse(
  readFileSync(
    join(import.meta.dirname, "..", "..", "..", "contracts", "developer", "sdk-conformance.json"),
    "utf8",
  ),
).webhooks.vectors;

const headersOf = (vector: Vector) => ({
  "webhook-id": vector.id,
  "webhook-timestamp": String(vector.timestamp),
  "webhook-signature": vector.signature,
});

describe("the shared webhook vectors, by the Standard Webhooks reference library", () => {
  afterEach(() => {
    vi.useRealTimers();
  });

  it("verifies every vector as signed and refuses each with one byte changed", () => {
    expect(vectors.length).toBeGreaterThanOrEqual(4);
    for (const vector of vectors) {
      vi.useFakeTimers({ now: vector.timestamp * 1000 });
      const verifier = new Webhook(vector.secret);
      expect(() => verifier.verify(vector.payload, headersOf(vector)), vector.name).not.toThrow();
      // The control: the same headers over a changed body must be refused, or the pass above is
      // a library being polite rather than a signature being checked.
      expect(() => verifier.verify(`${vector.payload} `, headersOf(vector)), vector.name).toThrow();
    }
  });

  it("hands back a version 2 body whose id is the event, not the delivery", () => {
    const v2 = vectors.find((vector) => vector.name === "a-v2-delivery-names-its-event");
    expect(v2, "the v2 vector is in the shared file").toBeDefined();
    if (!v2) return;
    vi.useFakeTimers({ now: v2.timestamp * 1000 });
    const body = new Webhook(v2.secret).verify(v2.payload, headersOf(v2)) as {
      id: string;
      type: string;
      timestamp: number;
      data: { schema_version: number; slot_id: string };
    };
    expect(body.type).toBe("time.slot_won");
    expect(body.id).toMatch(/^[0-9A-HJKMNP-TV-Z]{26}$/);
    expect(body.id).not.toBe(v2.id);
    expect(body.data.schema_version).toBe(2);
    expect(body.data.slot_id).toBeTruthy();
  });
});

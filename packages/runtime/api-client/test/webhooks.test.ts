// SPDX-License-Identifier: Apache-2.0
/**
 * `verifyWebhook` against the SHARED vectors — the same file `crates/plugins/webhooks/src/sign.rs`
 * is tested against, so what the Rust signer produces and what this verifier accepts are one set of
 * bytes, and the first of them is the Standard Webhooks specification's own worked example.
 *
 * Every refusal below is asserted by its `reason`, not merely by "it threw": a verifier that threw
 * `bad_signature` for a stale timestamp would pass a throws-anything test and mislead every
 * integrator reading their logs.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

import { verifyWebhook, WebhookVerificationError } from "../src/index.ts";

type Vector = {
  readonly name: string;
  readonly secret: string;
  readonly id: string;
  readonly timestamp: number;
  readonly payload: string;
  readonly signature: string;
};

const FIXTURE = join(
  dirname(fileURLToPath(import.meta.url)),
  "..",
  "..",
  "..",
  "..",
  "contracts",
  "developer",
  "sdk-conformance.json",
);
const vectors: Vector[] = JSON.parse(readFileSync(FIXTURE, "utf8")).webhooks.vectors;
const [standard, delivery] = vectors as [Vector, Vector, ...Vector[]];

const headersOf = (vector: Vector, overrides: Record<string, string> = {}) => ({
  "webhook-id": vector.id,
  "webhook-timestamp": String(vector.timestamp),
  "webhook-signature": vector.signature,
  ...overrides,
});

/** The `reason` a verification was refused with; fails the test if it verified. */
async function refusal(promise: Promise<unknown>): Promise<string> {
  try {
    await promise;
  } catch (error) {
    if (error instanceof WebhookVerificationError) return error.reason;
    throw error;
  }
  return assert.fail("the delivery verified and should not have");
}

test("the shared vectors are present, and the first is the specification's own example", () => {
  assert.ok(vectors.length >= 4, `only ${vectors.length} vectors`);
  assert.equal(standard.name, "standard-webhooks-worked-example");
  assert.equal(standard.signature, "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=");
});

test("every Ever Now-shaped vector verifies and hands back its event", async () => {
  for (const vector of vectors.slice(1)) {
    const event = await verifyWebhook({
      secret: vector.secret,
      headers: headersOf(vector),
      payload: vector.payload,
      now: vector.timestamp,
    });
    assert.equal(event.id, vector.id, vector.name);
    assert.equal(event.timestamp, vector.timestamp, vector.name);
    assert.equal(event.type, JSON.parse(vector.payload).type, vector.name);
  }
});

test("the specification's example passes the signature and is refused only as not-an-Ever-Now-event", async () => {
  // Its body is `{"test": …}` with no event type. `bad_payload` — not `bad_signature` — is the
  // proof that the HMAC matched the published value before the body was ever read.
  assert.equal(
    await refusal(
      verifyWebhook({
        secret: standard.secret,
        headers: headersOf(standard),
        payload: standard.payload,
        now: standard.timestamp,
      }),
    ),
    "bad_payload",
  );
});

test("a v2 body names its event: eventId is the body's id, not the delivery's", async () => {
  // Spec 033: the body is `{id, type, timestamp, data}` and its `id` is the EVENT, the key a
  // receiver dedupes on across retries, endpoints and the replay; `webhook-id` is the delivery.
  const v2 = vectors.find((vector) => vector.name === "a-v2-delivery-names-its-event");
  assert.ok(v2, "the v2 vector is in the shared file");
  const body = JSON.parse(v2.payload) as { id: string; data: { schema_version: number } };
  const event = await verifyWebhook({
    secret: v2.secret,
    headers: headersOf(v2),
    payload: v2.payload,
    now: v2.timestamp,
  });
  assert.equal(event.eventId, body.id);
  assert.equal(event.id, v2.id);
  assert.notEqual(event.eventId, event.id);
  assert.equal(body.data.schema_version, 2);
  // The control: a tampered v2 body is refused like any other.
  assert.equal(
    await refusal(
      verifyWebhook({
        secret: v2.secret,
        headers: headersOf(v2),
        payload: v2.payload.replace('"buy_now"', '"auction"'),
        now: v2.timestamp,
      }),
    ),
    "bad_signature",
  );
  // A body from before events carried an id hands back none, rather than inventing one.
  const older = await verifyWebhook({
    secret: delivery.secret,
    headers: headersOf(delivery),
    payload: delivery.payload,
    now: delivery.timestamp,
  });
  assert.equal(older.eventId, undefined);
});

test("a changed id, timestamp, body or signature is refused as bad_signature", async () => {
  const base = { secret: delivery.secret, payload: delivery.payload, now: delivery.timestamp };
  const flipped = `${delivery.signature.slice(0, -2)}${delivery.signature.endsWith("A=") ? "B=" : "A="}`;
  const cases: Array<[string, Parameters<typeof verifyWebhook>[0]]> = [
    ["id", { ...base, headers: headersOf(delivery, { "webhook-id": `${delivery.id}X` }) }],
    [
      "timestamp",
      {
        ...base,
        headers: headersOf(delivery, { "webhook-timestamp": String(delivery.timestamp + 1) }),
      },
    ],
    ["body", { ...base, headers: headersOf(delivery), payload: `${delivery.payload} ` }],
    ["signature", { ...base, headers: headersOf(delivery, { "webhook-signature": flipped }) }],
  ];
  for (const [what, input] of cases) {
    assert.equal(await refusal(verifyWebhook(input)), "bad_signature", `a changed ${what}`);
  }
});

test("outside the tolerance is stale, and the boundary itself is accepted", async () => {
  const at = (now: number) =>
    verifyWebhook({
      secret: delivery.secret,
      headers: headersOf(delivery),
      payload: delivery.payload,
      now,
    });
  assert.equal(await refusal(at(delivery.timestamp + 301)), "stale_timestamp");
  assert.equal(await refusal(at(delivery.timestamp - 301)), "stale_timestamp");
  // The control: exactly 300 seconds either way still verifies.
  assert.equal((await at(delivery.timestamp + 300)).id, delivery.id);
  assert.equal((await at(delivery.timestamp - 300)).id, delivery.id);
});

test("any matching v1 signature in the list verifies, and only v1 counts", async () => {
  const input = (signature: string) => ({
    secret: delivery.secret,
    headers: headersOf(delivery, { "webhook-signature": signature }),
    payload: delivery.payload,
    now: delivery.timestamp,
  });
  // A rotation sends old and new signatures side by side.
  assert.equal((await verifyWebhook(input(`v1,AAAA ${delivery.signature}`))).id, delivery.id);
  assert.equal(
    await refusal(verifyWebhook(input(`v2,${delivery.signature.slice("v1,".length)}`))),
    "bad_signature",
  );
});

test("missing headers and a malformed secret are refused before any signature is computed", async () => {
  const base = { payload: delivery.payload, now: delivery.timestamp };
  const noId = headersOf(delivery);
  delete (noId as Record<string, string>)["webhook-id"];
  assert.equal(
    await refusal(verifyWebhook({ ...base, secret: delivery.secret, headers: noId })),
    "missing_header",
  );
  assert.equal(
    await refusal(
      verifyWebhook({
        ...base,
        secret: delivery.secret.slice("whsec_".length),
        headers: headersOf(delivery),
      }),
    ),
    "bad_secret",
  );
  assert.equal(
    await refusal(
      verifyWebhook({ ...base, secret: "whsec_!!!not-base64!!!", headers: headersOf(delivery) }),
    ),
    "bad_secret",
  );
});

test("a Headers object works, and header names are read case-insensitively", async () => {
  const input = { secret: delivery.secret, payload: delivery.payload, now: delivery.timestamp };
  assert.equal(
    (await verifyWebhook({ ...input, headers: new Headers(headersOf(delivery)) })).id,
    delivery.id,
  );
  assert.equal(
    (
      await verifyWebhook({
        ...input,
        headers: {
          "Webhook-Id": delivery.id,
          "Webhook-Timestamp": String(delivery.timestamp),
          "Webhook-Signature": delivery.signature,
        },
      })
    ).id,
    delivery.id,
  );
});

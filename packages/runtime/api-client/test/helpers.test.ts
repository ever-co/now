// SPDX-License-Identifier: Apache-2.0
/**
 * The replay walker and the idempotency key, against a recorded `fetch`.
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { createClient, idempotencyKey, replayEvents } from "../src/index.ts";

/** A client whose `GET /v1/events` answers from `pages`, keyed by the `after` it was asked for. */
function replaying(pages: Record<string, unknown>) {
  const urls: string[] = [];
  const fetch = async (input: RequestInfo | URL) => {
    const url = new URL(String(input));
    urls.push(url.pathname + url.search);
    const page = pages[url.searchParams.get("after") ?? ""];
    return new Response(JSON.stringify(page ?? { events: [], next_after: null }), {
      headers: { "content-type": "application/json" },
    });
  };
  return {
    urls,
    client: createClient({
      baseUrl: "https://now.example.test",
      fetch: fetch as typeof globalThis.fetch,
    }),
  };
}

const event = (id: string) => ({ id, type: "bid.outbid", data: { id } });

test("replay walks every page by next_after, keeps the limit, and stops at the empty page", async () => {
  const { client, urls } = replaying({
    "": { events: [event("e1"), event("e2")], next_after: "e2", limit: 2 },
    e2: { events: [event("e3")], next_after: "e3", limit: 2 },
    e3: { events: [], next_after: null, limit: 2 },
  });
  const seen: string[] = [];
  for await (const replayed of replayEvents(client, { limit: 2 })) seen.push(replayed.id);
  assert.deepEqual(seen, ["e1", "e2", "e3"]);
  assert.deepEqual(urls, [
    "/v1/events?limit=2",
    "/v1/events?after=e2&limit=2",
    "/v1/events?after=e3&limit=2",
  ]);
});

test("replay starts after the cursor it is given", async () => {
  const { client, urls } = replaying({
    e7: { events: [event("e8")], next_after: "e8" },
  });
  const seen: string[] = [];
  for await (const replayed of replayEvents(client, { after: "e7" })) seen.push(replayed.id);
  assert.deepEqual(seen, ["e8"]);
  assert.equal(urls[0], "/v1/events?after=e7");
});

test("a cursor that does not move is an error, not a loop", async () => {
  const { client, urls } = replaying({
    "": { events: [event("e1")], next_after: "e1" },
    e1: { events: [event("e1")], next_after: "e1" },
  });
  await assert.rejects(async () => {
    for await (const _ of replayEvents(client)) {
      // drain
    }
  }, /returned the cursor it was given/);
  assert.equal(urls.length, 2, "the walker kept asking for the same page");
});

test("an answer that is not a replay page is refused", async () => {
  const { client } = replaying({ "": { nothing: true } });
  await assert.rejects(async () => {
    for await (const _ of replayEvents(client)) {
      // drain
    }
  }, /did not answer with a replay page/);
});

test("idempotency keys are fresh every time", () => {
  const first = idempotencyKey();
  const second = idempotencyKey();
  assert.notEqual(first, second);
  assert.match(first, /^[0-9a-f-]{36}$/);
  assert.ok(first.length <= 128, "the API accepts at most 128 characters");
});

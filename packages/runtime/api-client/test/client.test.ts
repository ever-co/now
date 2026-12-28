// SPDX-License-Identifier: Apache-2.0
/**
 * The client against a recorded `fetch`: what it sends, what it refuses to send, and what it makes
 * of the answer. No network, no server — the wire is the thing under test, so the test holds it.
 */

import assert from "node:assert/strict";
import { test } from "node:test";

import { createClient, EverNowProblem } from "../src/index.ts";

type Call = { readonly url: string; readonly init: RequestInit };

/** A `fetch` that records every call and answers from `respond`. */
function recording(respond: (call: Call) => Response) {
  const calls: Call[] = [];
  const fetch = async (input: RequestInfo | URL, init: RequestInit = {}) => {
    const call = { url: String(input), init };
    calls.push(call);
    return respond(call);
  };
  return { calls, fetch: fetch as typeof globalThis.fetch };
}

const json = (body: unknown, status = 200, type = "application/json") =>
  new Response(JSON.stringify(body), { status, headers: { "content-type": type } });

const headerOf = (call: Call | undefined, name: string) =>
  (call?.init.headers as Record<string, string> | undefined)?.[name];

test("a call builds the router's path, encodes its parameters and leaves absent query values out", async () => {
  const wire = recording(() => json({ tag: "a b/c", entries: [] }));
  const client = createClient({ baseUrl: "https://now.example.test/", fetch: wire.fetch });
  const body = await client.request("GET /v1/tags/{slug}/board", {
    path: { slug: "a b/c" },
    query: { market: "agent", limit: 5, sort: undefined, after: null },
  });
  assert.deepEqual(body, { tag: "a b/c", entries: [] });
  assert.equal(wire.calls.length, 1);
  assert.equal(
    wire.calls[0]?.url,
    "https://now.example.test/v1/tags/a%20b%2Fc/board?market=agent&limit=5",
  );
  assert.equal(wire.calls[0]?.init.method, "GET");
  assert.equal(client.baseUrl, "https://now.example.test");
});

test("an API key is sent as a Bearer credential, and nothing is sent without one", async () => {
  const keyed = recording(() => json({}));
  await createClient({
    baseUrl: "https://now.example.test",
    apiKey: "ever_now_live_x",
    fetch: keyed.fetch,
  }).request("GET /v1/stats");
  assert.equal(headerOf(keyed.calls[0], "authorization"), "Bearer ever_now_live_x");

  // The control: the same call with no key carries no Authorization at all.
  const open = recording(() => json({}));
  await createClient({ baseUrl: "https://now.example.test", fetch: open.fetch }).request(
    "GET /v1/stats",
  );
  assert.equal(headerOf(open.calls[0], "authorization"), undefined);
});

test("a body is sent as JSON with its content type", async () => {
  const wire = recording(() => json({ ok: true }, 201));
  await createClient({ baseUrl: "https://now.example.test", fetch: wire.fetch }).request(
    "POST /v1/sellers/{seller}/bids",
    { path: { seller: "maya" }, body: { amount_minor: 5000, idempotency_key: "k-1" } },
  );
  assert.equal(wire.calls[0]?.init.method, "POST");
  assert.equal(headerOf(wire.calls[0], "content-type"), "application/json");
  assert.equal(
    wire.calls[0]?.init.body,
    JSON.stringify({ amount_minor: 5000, idempotency_key: "k-1" }),
  );
});

test("a missing path parameter is refused before anything is sent", async () => {
  const wire = recording(() => json({}));
  const client = createClient({ baseUrl: "https://now.example.test", fetch: wire.fetch });
  await assert.rejects(
    client.request("GET /v1/profiles/{handle}", { path: { handle: "" } }),
    /needs the path parameter "handle"/,
  );
  assert.equal(wire.calls.length, 0, "a request left with an empty path segment");
  // The control: the same call with the parameter is sent.
  await client.request("GET /v1/profiles/{handle}", { path: { handle: "maya" } });
  assert.equal(wire.calls.length, 1);
});

test("a problem body becomes a EverNowProblem carrying the code to branch on", async () => {
  const problem = {
    type: "about:blank",
    title: "Payment Required",
    status: 402,
    detail: "payment_required: this lane takes a checkout",
    code: "payment_required",
  };
  const wire = recording(() => json(problem, 402, "application/problem+json"));
  const client = createClient({ baseUrl: "https://now.example.test", fetch: wire.fetch });
  await assert.rejects(client.request("GET /v1/stats"), (error: unknown) => {
    assert.ok(error instanceof EverNowProblem);
    assert.equal(error.status, 402);
    assert.equal(error.code, "payment_required");
    assert.equal(error.detail, problem.detail);
    assert.equal(error.title, "Payment Required");
    return true;
  });
});

test("a failure that is not a problem body is still a EverNowProblem, with the text kept", async () => {
  const wire = recording(
    () =>
      new Response("<html>bad gateway</html>", {
        status: 502,
        headers: { "content-type": "text/html" },
      }),
  );
  await assert.rejects(
    createClient({ baseUrl: "https://now.example.test", fetch: wire.fetch }).request(
      "GET /v1/stats",
    ),
    (error: unknown) => {
      assert.ok(error instanceof EverNowProblem);
      assert.equal(error.status, 502);
      assert.equal(error.code, undefined);
      assert.match(error.detail ?? "", /bad gateway/);
      return true;
    },
  );
});

test("a failed call is never retried", async () => {
  const wire = recording(() =>
    json({ title: "Service Unavailable" }, 503, "application/problem+json"),
  );
  await assert.rejects(
    createClient({ baseUrl: "https://now.example.test", fetch: wire.fetch }).request(
      "GET /v1/stats",
    ),
    EverNowProblem,
  );
  assert.equal(wire.calls.length, 1, "the client retried a failed call on its own");
});

test("an operation the router does not mount is refused", async () => {
  const wire = recording(() => json({}));
  const client = createClient({ baseUrl: "https://now.example.test", fetch: wire.fetch });
  await assert.rejects(client.request("GET /v1/nope" as never), /unknown operation/);
  assert.equal(wire.calls.length, 0);
});

test("raw hands back the Response whatever its status; request decodes empty and text bodies", async () => {
  const wire = recording((call) => {
    if (call.url.includes("/out/")) {
      return new Response(null, { status: 302, headers: { location: "https://elsewhere.test/" } });
    }
    if (call.url.endsWith("/healthz"))
      return new Response("ok", { headers: { "content-type": "text/plain" } });
    return new Response(null, { status: 204 });
  });
  const client = createClient({ baseUrl: "https://now.example.test", fetch: wire.fetch });
  const redirect = await client.raw("GET /out/{id}", { path: { id: "01JA" } });
  assert.equal(redirect.status, 302);
  assert.equal(await client.request("GET /healthz"), "ok");
  assert.equal(await client.request("GET /v1/my/overview"), undefined);
});

test("baseUrl must be an http(s) origin", () => {
  assert.throws(() => createClient({ baseUrl: "now.ever.co" }), TypeError);
  assert.throws(() => createClient({ baseUrl: "ftp://now.ever.co" }), TypeError);
  // The control: an ordinary origin is accepted.
  assert.equal(createClient({ baseUrl: "https://now.ever.co" }).baseUrl, "https://now.ever.co");
});

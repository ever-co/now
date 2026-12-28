// SPDX-License-Identifier: Apache-2.0
/**
 * `GET /v1/openapi.json` — the machine-readable index, checked against the server that serves it.
 *
 * # What this adds that the Rust test cannot
 *
 * `crates/api/tests/openapi.rs` holds the document level with the router's SOURCE — it parses
 * `lib.rs` and refuses any disagreement in either direction. That is the strong check and it is
 * where the row's named control lives.
 *
 * What it cannot do is prove the document is actually served, under a content type a client will
 * parse, by a process with no database behind it, and that the routes it lists ANSWER. A document
 * that is correct about a server nobody can reach is a file, not an API description. So this spec
 * takes the paths out of the live document and calls a sample of them, and requires each to be
 * something other than "not found".
 *
 * # Why the sample is the parameterless GETs and not everything
 *
 * A path with `{id}` in it needs a real id, and inventing one would turn a coverage assertion into
 * a fixture. A POST would place a bid. The parameterless public GETs are the set this spec can
 * call honestly, they are a third of the surface, and 404 on ANY of them means the document and
 * the router have parted company in a way the source-level test could not see — a route renamed in
 * a nest, a prefix lost, a deployment serving an older binary than its document claims.
 */

import { expect, test } from "@playwright/test";

import { API } from "./helpers";

type Document = {
  openapi: string;
  info: { version: string; title: string };
  servers: { url: string }[];
  paths: Record<string, Record<string, { summary?: string; "x-ever-now-auth"?: string }>>;
  "x-ever-now-schemas": { described: boolean; why: string; reference: string };
};

async function fetchDocument(): Promise<{ response: Response; body: Document }> {
  const response = await fetch(`${API}/v1/openapi.json`);
  return { response, body: (await response.json()) as Document };
}

test("the document is served as JSON, by the build that serves the routes", async () => {
  const { response, body } = await fetchDocument();

  expect(response.status).toBe(200);
  expect(response.headers.get("content-type") ?? "").toContain("application/json");
  expect(body.openapi).toBe("3.1.0");

  // The version is the RUNNING build, not a literal — so a document saved from two deployments
  // says which is which. Compared against the health endpoint, which is the other thing that
  // answers this question, because a version field agreeing with itself proves nothing.
  const running = (await (await fetch(`${API}/healthz/version`)).text()).trim();
  expect(body.info.version, "the document names a build other than the one serving it").toBe(
    running,
  );
});

test("every parameterless public GET the document lists actually answers", async () => {
  const { body } = await fetchDocument();

  const callable = Object.entries(body.paths)
    .filter(([path]) => !path.includes("{"))
    .flatMap(([path, methods]) =>
      Object.entries(methods)
        .filter(
          ([method, operation]) => method === "get" && operation["x-ever-now-auth"] === "none",
        )
        .map(([, operation]) => ({ path, operation })),
    );

  // THE CONTROL FIRST. A filter that selected nothing would make every assertion below vacuous,
  // and "the loop found no work" is indistinguishable from "everything passed".
  expect(
    callable.length,
    "the document lists no parameterless public GET at all — the filter, not the API, is wrong",
  ).toBeGreaterThan(8);

  const missing: string[] = [];
  for (const { path } of callable) {
    const response = await fetch(`${API}${path}`);
    // Not `ok`: `/v1/dev/mail` and the checkout reads may legitimately answer 4xx short of 404 on
    // a stack without the door or the rail, and that is a configured deployment rather than a
    // document that lies. 404 is the one answer that means "the document names a route this
    // server does not have", which is the failure this test exists for.
    if (response.status === 404) missing.push(`${path} -> 404`);
  }
  expect(missing, "the document lists routes this server does not serve").toEqual([]);
});

test("the document says its schemas are absent, and points at the page that has them", async () => {
  const { body } = await fetchDocument();

  // An integrator generating a client needs to learn this from the bytes, not from our source.
  expect(body["x-ever-now-schemas"].described).toBe(false);
  expect(body["x-ever-now-schemas"].why).toContain("generated");
  expect(body["x-ever-now-schemas"].reference).toMatch(/\/docs\/api$/);

  // And the pointer resolves. A reference to a page that 404s is worse than no reference: it
  // spends the reader's trust once and then their afternoon.
  const reference = await fetch(body["x-ever-now-schemas"].reference);
  expect(reference.status, `${body["x-ever-now-schemas"].reference} did not answer`).toBeLessThan(
    400,
  );
});

test("the routes an integrator is most likely to start from are all in it", async () => {
  const { body } = await fetchDocument();

  // Named rather than counted. A count assertion goes green on sixty-six of the wrong routes, and
  // these five are the ones a developer platform is judged by: read a market, buy time, know who
  // you are, be told when something happens, and recover what you missed.
  const expected: [string, string][] = [
    ["/v1/sellers/{seller}/market", "get"],
    ["/v1/sellers/{seller}/bids", "post"],
    ["/v1/me", "get"],
    ["/v1/my/webhooks", "post"],
    ["/v1/events", "get"],
  ];
  for (const [path, method] of expected) {
    expect(
      body.paths[path]?.[method],
      `${method.toUpperCase()} ${path} is not in the document`,
    ).toBeDefined();
  }

  // The desk carries both halves. A generated client that could read an operator's endpoints but
  // not register one would be a client that cannot do the thing the desk is for.
  expect(Object.keys(body.paths["/v1/my/webhooks"] ?? {}).sort()).toEqual(["get", "post"]);
});

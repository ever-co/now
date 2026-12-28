# `@ever-now/api-client` — the Ever Now TypeScript client

A zero-dependency client for the Ever Now HTTP API. It needs `fetch` and `crypto.subtle` and nothing
else, so it runs on Node 20+, Deno, Bun, edge runtimes and in a browser.

**It is not published.** It lives in this repository and is `private: true` — see the second table
for why, and for everything else it does not do yet.

## What is built

| | |
|---|---|
| **Every route, keyed by the router's own spelling** | `OPERATIONS` is generated from the OpenAPI document (`GET /v1/openapi.json`, built from `crates/api/src/openapi.rs`), so the client can call exactly what the API mounts. `client.request("GET /v1/tags/{slug}/board", { path: { slug: "rust" } })` — `path` is required exactly when the path has parameters, and an operation the router does not mount does not type-check. |
| **Refusals as one type** | Every non-2xx throws a `EverNowProblem` built from the RFC 9457 body. Branch on `code` (`payment_required`, `console_only`, `cap_exceeded`, …), never on `detail`, which is prose. |
| **Webhook verification** | `verifyWebhook({ secret, headers, payload })` — Standard Webhooks with Web Crypto: the raw body, the id and the timestamp are all signed, the comparison is constant-time, and a delivery more than 300 s from your clock is refused as a replay. Tested against the same vectors the Rust signer is (`contracts/developer/sdk-conformance.json`). |
| **Event replay** | `replayEvents(client, { after })` walks `GET /v1/events` by the API's `next_after` cursor — the recovery path when a receiver was down longer than the retry ladder lasts. |
| **Writes that can be repeated safely** | `idempotencyKey()` makes the key every bid, claim and checkout takes. **The client never retries**: resending a write is your decision, with the key you kept. |

## What it is not, yet — and why

| Not built | Why |
|---|---|
| Published to npm | Spec 020 gate 5 — the package identity, registry namespace and responsible publisher are unruled. Until they are, this stays in the repository. |
| Typed request and response bodies | The document states paths, methods and credentials but deliberately **no** schemas (`x-ever-now-schemas.described: false`): a schema that is approximately right generates a client that is confidently wrong. Bodies are `unknown`; `/docs/api` documents each route's fields. `tools/sdk/generate.mjs` refuses to run the day the document starts describing bodies, so that change cannot land half-done. |
| `verifyClickthrough` | There is nothing to verify: `/out/{id}` redirects without signed `ever_now_*` parameters. |
| `confirmations.get` | `GET /v1/confirmations/{token}` is not mounted — spec 020's payment-confirmation binding and its gate are open. |
| Rust and Python clients, a public CLI | Spec 020 FR-052 and FR-058; not started. |

## Use

```ts
import { EverNowProblem, createClient, verifyWebhook } from "@ever-now/api-client";

const ever_now = createClient({ baseUrl: "https://now.ever.co", apiKey: process.env.EVER_NOW_KEY });

const board = await ever_now.request("GET /v1/tags/{slug}/board", {
  path: { slug: "rust" },
  query: { market: "human", limit: 10 },
});

try {
  await ever_now.request("POST /v1/sellers/{seller}/bids", {
    path: { seller: "maya-chen" },
    body: { amount_minor: 5_000, idempotency_key: key },
  });
} catch (error) {
  if (error instanceof EverNowProblem && error.code === "payment_required") {
    // this deployment takes the checkout lane
  }
}

// In your webhook handler — with the body exactly as received, before any JSON parsing:
const event = await verifyWebhook({ secret: process.env.EVER_NOW_WHSEC, headers: request.headers, payload });
```

## Regenerating

The generated surface can go stale in two places, and CI fails on either:

1. Change `crates/api/src/openapi.rs`. `crates/api/tests/openapi.rs` holds it level with the router.
2. Refresh the snapshot: `EVER_NOW_WRITE_SDK_SNAPSHOT=1 cargo test -p ever-now-api --test openapi`. The
   same test, without the variable, fails when `openapi.json` no longer matches the table.
3. Regenerate: `node tools/sdk/generate.mjs`. `test/generated.test.ts` fails when `src/generated.ts`
   no longer matches the snapshot, or when two runs disagree.

## Tests

`pnpm --filter @ever-now/api-client test` — Node's own test runner and type stripping, no dependency.

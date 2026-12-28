# Research: Developer Platform

## Confirmed repository state

- `crates/api/src/lib.rs` manually mounts the current HTTP router; no canonical OpenAPI artifact is present.
- `apps/web/src/routes/docs/api.tsx` is a hand-maintained route reference and explicitly states there is no compatibility guarantee.
- `apps/web/src/routes/docs/mcp.tsx` truthfully says there is no MCP server and offers no connection string or tool catalogue.
- `packages/runtime/api-client/src/index.ts`, `packages/sdk/plugin-sdk/src/index.ts` and `packages/contract/plugin-contract/src/index.ts` are empty generated scaffolds.
- `crates/plugin-api/src/manifest.rs` declares `Capability::McpTool`, but `registry.rs` has no MCP contribution and repository code has no MCP server.
- `crates/core/src/event.rs` and the core outbox already provide stable committed event identities suitable for fan-out; external delivery must consume them rather than create parallel facts.
- API bid/claim writes already require caller idempotency keys, but the current docs describe body-supplied identities and pre-launch auth gaps. Feature 007/011 authority work must land before developer surfaces can claim launch readiness.
- `crates/cli` is currently an operational CLI (migrate, seed, health, plugins, ledger verification), not a public generated API client.
- Root `Cargo.toml` is an explicit workspace; `crates/sdk`, `crates/webhooks`, `crates/sandbox` and `packages/sdk/python` do not exist and therefore require manifest/package/workspace scaffolding before source-generation tasks.

## Confirmed dependency contracts

- Feature 007 solely owns opaque HttpOnly browser sessions and its browser route inventory requires exact raw Origin, supported Content-Type, CSRF and private/no-store behavior. Feature 020 cannot persist or prefix a session.
- Feature 010 separates payment operation state, `provider_outcome` and `application_state`; provider success alone does not mean the domain/ledger result was applied.
- Feature 011 is the sole immutable action manifest and ActionRun authority. Its exact side-effect values are `read`, `non_money_write`, `money_prepare`, `money_execute`, `authority_write` and `staff_write`.
- Feature 012 requires the applicable legal package/consent receipt before the first durable money effect and preserves immutable package/document/act/fingerprint evidence.
- External developer payloads may not carry evidence upload URLs, files or raw evidence; D109 allows evidence uploads in-product only.

## Standards decisions

### OpenAPI and JSON Schema

Use OpenAPI 3.1.x and its JSON Schema 2020-12 alignment because the feature brief requires 3.1 and the repository validators already support strict draft 2020. Stable unique `operationId` values are contract identities, not display labels. Pin an exact patch version in generation tooling and record it in release evidence.

Primary source: [OpenAPI Specification](https://spec.openapis.org/oas/) and [OpenAPI 3.1.1 operation rules](https://spec.openapis.org/oas/v3.1.1.html).

### Problem Details

Use RFC 9457 `application/problem+json`. Each Ever Now problem code maps to a resolvable Ever Now-owned type URI, while safe extensions carry request/action stage, retry/continuation and validation details. RFC 9457 replaced RFC 7807; do not generate a private one-off error envelope.

Primary source: [RFC 9457](https://www.rfc-editor.org/rfc/rfc9457.html).

### MCP

Generate MCP tools from the action registry and pin the implemented protocol revision. As of this research, official MCP material identifies the 2026-07-28 revision and Streamable HTTP support, including stricter authorization/header agreement and task lifecycle. The implementation must use the current stable SDK/spec at build time and record the negotiated protocol revision; this spec deliberately does not freeze a future-stale SDK package number.

The Official MCP Registry stores metadata and validates referenced artifacts/remote servers; registry publication therefore needs both publisher proof and post-publication reachability evidence. Registry metadata versions are immutable and the registry is still described as preview, so publication is evidence, not proof the server works.

Primary sources: [MCP 2026-07-28 release](https://blog.modelcontextprotocol.io/posts/2026-07-28-release-candidate/), [MCP TypeScript SDK revision support](https://ts.sdk.modelcontextprotocol.io/v2/migration/support-2026-07-28), [Official MCP Registry](https://registry.modelcontextprotocol.io/docs), and [registry publishing quickstart](https://modelcontextprotocol.io/registry/quickstart).

### OAuth

OAuth authorization-code clients require PKCE S256, exact redirect matching, issuer/audience validation, short-lived codes and refresh-token rotation/reuse detection. Publish authorization-server metadata. Secret-bearing browser implicit flows are not introduced.

Primary source: [RFC 9700 OAuth 2.0 Security Best Current Practice](https://www.rfc-editor.org/rfc/rfc9700.html).

### Webhook signatures

Adopt Standard Webhooks wire headers and signing input verbatim: `webhook-id`, `webhook-timestamp`, `webhook-signature`, signing `msg_id.timestamp.raw_body`. The event ID remains stable across retries; attempt identity/timestamp changes. Verify the raw bytes, not parsed/re-serialized JSON. Endpoint secrets are unique and rotation may overlap signatures.

Primary source: [Standard Webhooks specification](https://github.com/standard-webhooks/standard-webhooks/blob/main/spec/standard-webhooks.md).

## Architecture choices

### One Feature 011 registry, multiple Feature 020 transport projections

Feature 011's typed manifest is authoritative. Feature 020 adds a digest-locked transport projection keyed by `(action_id, contract_version, manifest_digest)`. It does not copy handler/authority/idempotency/legal/audit semantics or persist action runs/receipts. A compiler emits:

1. OpenAPI and public problem/event catalogues;
2. MCP tool schemas and dispatch table;
3. TypeScript, Rust and Python client inputs/outputs;
4. public CLI command metadata;
5. docs inventories and conformance manifests.

The runtime still dispatches through the Feature 011 executor and returns its safe ActionRun projection. Generated code cannot call plugin/domain internals directly, and projection generation fails on mixed generations.

### Fingerprints and idempotency

Canonicalize validated semantic input into a versioned representation before any adapter-specific type conversion. Hash action ID, principal/environment, semantic input and declared concurrency precondition. Never include presentation-only headers. Store only safe labels for caller idempotency keys. Reuse with another fingerprint returns a conflict; exact replay returns the original receipt.

### Credential normalization

Feature 007 sessions and Feature 020 API keys/OAuth access tokens validate through their owning verifier then produce the Feature 011 authority input: principal, account, environment, credential generation, scopes, operator constraints, expiry/revocation epoch and correlation label. Only API keys/OAuth are Feature 020 Credential rows. No adapter checks a `staff` flag.

### Webhook network posture

Validation occurs both at registration and immediately before connection. Reject redirects. Resolve all addresses, reject the whole set if any is disallowed, select/pin an approved address for the actual connection, and preserve TLS SNI/hostname verification. This prevents a public validation address from rebinding to metadata or an internal service.

Payload safety is structural, not a property-name blacklist. Each event type/version selects one closed, owner-digest-locked payload branch. Unknown/open branches and nested secrets, buyer-global identity or evidence-upload fields fail before delivery acquisition.

### Payment confirmation truth

Preserve the product-law GET exchange, opaque 15-minute single-use token and pairwise seller-scoped buyer reference. Grant issuance is proposed only from a unique successful Feature 010 capture whose `application_state` is `applied`, a completed Feature 011 ActionRun and a committed Feature 012 legal receipt for the same purchased Ever Now, seller account/destination and environment. Exchange reauthorizes the current developer credential and rereads those immutable references. Browser return, setup/authorize, pending/unknown, inadmissible/break and compensation states cannot yield a 200.

### MCP executable boundary

Pin `2026-07-28`. Every request carries `MCP-Protocol-Version` and `Mcp-Method`; named calls also carry `Mcp-Name`. The JSON Schema enumerates method-specific strict bodies, while the typed verifier performs the cross-instance name equality that standard JSON Schema cannot express. Task/subscription methods project Feature 011 continuations/runs and do not create another task store.

### Sandbox isolation

Isolation is resource-level, not a boolean column in production tables. Separate environment resources and keys make a missed `WHERE environment = ...` incapable of crossing the boundary. Account-generation fencing makes a reset deterministic under in-flight workers.

## Alternatives rejected

- **Hand-maintained OpenAPI/docs:** already drift-prone; cannot prove router completeness.
- **Separate MCP business logic:** creates authorization and money parity defects.
- **Webhook delivery from request handlers:** couples domain commits to customer networks and loses ambiguity/retry evidence.
- **Allow redirects after endpoint validation:** reopens SSRF at delivery time.
- **One database with only `test_mode` rows:** a query defect becomes a production isolation breach.
- **SDKs hand-written per language:** surface drift and inconsistent retry/error behavior.
- **A generic staff credential:** directly contradicts D26/D82 least-privilege scopes.

## Proposed implementation and open decisions

The transport projection, strict payload composition, dependency-digest verifier, confirmation bindings, package scaffolds and bounded worker/backpressure tests are proposed implementation. The seven approval gates in `spec.md` remain unresolved. Implementation can build configurable mechanisms and negative controls, but public launch evidence cannot select policy values by itself.

## Confirmed reciprocal dependency blockers — fail closed

- Current Feature 011 defines the authoritative manifest/ActionRun schema but has no registered Feature 020 `developer.*` action instances with exact versions/digests. Every corresponding REST/MCP/SDK/CLI operation remains unmounted until those owner-feature registrations exist.
- Current Feature 007 defines the public/internal OpenAPI split and raw browser security contract but has no Feature 020 console-route inventory entries. All `console-private` operations remain absent from the public contract and unmounted internally until an exact reciprocal inventory lands.
- Current Feature 010 and Feature 012 expose the required payment/application and legal-receipt truth, but neither publishes a Feature 020 confirmation-grant composition contract. `GET /v1/confirmations/{token}` remains unmounted until one exact F010/F011/F012 binding is accepted by all owners.
- Feature 018 and Feature 019 canonical packages/contracts are absent from the reviewed branch. Their operation/event/analytics projections are omitted rather than inferred. Dependency-lock generation must fail until exact canonical paths and digests land.

These are cross-feature delivery dependencies, not additional policy choices. No local placeholder, permissive schema branch or warning may make the affected surface launchable.

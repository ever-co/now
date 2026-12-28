# Implementation Plan: Developer Platform

## Technical context

- Rust/axum workspace with plugin/action abstractions, SQLx/Postgres, transactional outbox and operational `ever-now-admin`.
- SolidStart web/admin packages; generated TypeScript package scaffolds already exist.
- Canonical product package location: `specs/020-developer-platform`.
- Protocol baselines: OpenAPI 3.1.x + JSON Schema 2020-12, RFC 9457, pinned MCP 2026-07-28 Streamable HTTP, OAuth BCP, Standard Webhooks.

## Constitution and boundary checks

- No domain state machine is copied into an adapter.
- No new service is assumed: MCP and public REST attach to the existing Rust backend unless measurements prove isolation is required.
- Feature 020 composes the exact Feature 011 `(action_id, contract_version, manifest_digest)` manifest and ActionRun; it has no action/run/receipt writer.
- Feature 007 remains sole browser-session/cookie/raw-Origin/private-cache owner.
- Payment confirmation is a read/exchange projection of exact Feature 010 provider/application/ledger, Feature 011 run and Feature 012 consent truth.
- All external observations originate in committed domain outbox facts.
- All money uses minor units plus currency and caller idempotency.
- No approval-gated value is selected by implementation convenience.
- Protected external tests fail on unavailable dependencies rather than skipping.

## Delivery phases

### Phase A — Registry and executable contract

Import the digest-locked Feature 011 manifest and add only transport metadata keyed to its immutable action generation. Bind every mounted route; generate/lint the composed OpenAPI, problems, strict event unions and docs inventories. Reject mixed manifest generations before adding new surfaces.

### Phase B — Authority and credentials

Compose the Feature 007 browser route/session contract, then implement only developer API-key/OAuth persistence and verification, exact named scopes, audit facts, rotation/revocation fences and normalized Feature 011 authority input. Add OAuth only after products/scopes are chosen; otherwise keep the route absent and gate explicit.

### Phase C — MCP, client generation and CLI

Generate MCP catalogue/dispatch and serve pinned 2026-07-28 Streamable HTTP through the existing backend, including executable JSON-RPC/header agreement contracts and structured continuation states. Scaffold absent Rust/Python package manifests before generated sources. Generate TypeScript first, then Rust/Python, with shared black-box fixtures. Extend the CLI through the generated client rather than domain internals.

### Phase D — External webhook plane

Add endpoint console/API, network-policy verifier, Standard Webhooks signer, strict digest-locked least-data payload unions, durable bounded per-partition dispatcher, attempts/DLQ/replay and observability. Consume the existing core outbox and keep evidence files and upload ids out of every webhook payload (D109 allows the uploads in-product).

### Phase E — Confirmations and sandbox

Add allow-listed success destinations and atomic confirmation exchange only after exact F010 provider/application/ledger, F011 action-run and F012 consent bindings are complete. Provision physically separate sandbox resources, account-generation reset fencing, deterministic scenario controls and kill/restart tests.

### Phase F — Docs, registry and launch evidence

Generate `/docs/api`, `/docs/mcp`, changelog, SDK guides and examples. Publish only after approval gates close, complete protected conformance passes and post-publication registry/artifact reachability is proven.

## Dependency sequence

1. Pin Feature 007/010/011/012/018/019 exact contract paths and digests.
2. Compose Feature 011 manifest/ActionRun and Feature 007 browser authority; reject mixed generations.
3. Compose domain action/event registrations, strict payload branches and transport metadata.
4. Generate OpenAPI/MCP and parity tests; scaffold absent SDK/webhook/sandbox packages before source tasks.
5. Add developer credentials/scopes, then MCP/SDK/CLI adapters.
6. Deliver external webhooks from the core outbox with bounded leases/restart recovery.
7. Add payment confirmation only from exact F010/F011/F012 historic truth.
8. Add sandbox physical resources, reset controls and restart fencing.
9. Run 100k relation/query-plan, concurrency/backpressure and bounded-soak evidence.
10. Generate docs, package/registry publication and same-run/SHA release evidence.

## Migration and rollback

All Feature 020 persistence is additive. Deploy the transport projection/OpenAPI in report-only comparison first, then make any F007/F010/F011/F012 digest mismatch blocking. Credential/webhook/confirmation tables can remain unused until feature flags and approval gates open. Adapter rollback disables exposure without deleting sessions, payment/ledger truth, action runs, legal receipts, audit or delivery records. A projection schema downgrade is forbidden if active artifacts depend on newer meanings; roll forward with compatible definitions.

## Verification strategy

- Unit/property: canonicalization, scopes, redaction, cursors, signature inputs, network address classes.
- Contract: strict schemas, positive/negative fixtures, OAS lint, router/registry diff, SDK generation diff.
- Integration: real Postgres Feature 011 run/replay projections and revocation, webhook leases/DLQ/crash reclaim, confirmation F010/F011/F012 atomicity, sandbox fencing/restart.
- E2E/browser: docs copy/paste, key console, endpoint verification, MCP reference client, exact API examples.
- Scale/adversarial: independent 100k corpora/query plans for each high-cardinality relation, webhook storm, revocation races, bounded MCP backpressure, client load/soak, DNS rebinding/SSRF and reset/worker crash races.
- Release: exact same repository/run/SHA/digests, decided gate evidence, protected non-skipping provider lanes, known-bad controls, registry lookup and artifact reachability.

## Complexity tracking

| Choice | Why required | Simpler alternative rejected |
|---|---|---|
| Typed transport projection/compiler | One Feature 011 semantic inventory across five transports | A Feature 020 semantic registry would create conflicting authority/run truth |
| Physical sandbox separation | Makes cross-environment query bugs non-catastrophic | `test_mode` column is not isolation |
| Durable webhook attempts/DLQ | At-least-once delivery and ambiguity evidence | Inline HTTP loses retries and couples commits |
| Credential generation fencing | Revocation/reset races must fail closed | Cache-only revocation has an unsafe window |

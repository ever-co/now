# Quickstart and Acceptance Runbook

This runbook is an implementation target. Commands/URLs that do not exist yet MUST remain marked unavailable in public docs; do not publish aspirational copy as working instructions.

## 1. Prove the contract build

From a clean checkout at the evidence SHA:

1. Verify the exact Feature 007/010/011/012/018/019 contract paths/digests, then compile only the Feature 020 transport projection of the Feature 011 manifest.
2. Scaffold absent Rust crate manifests/workspace membership and Python build/package metadata before any generated source.
3. Generate OpenAPI, strict problem/event unions, MCP catalogue/executable 2026-07-28 exchange schema, TypeScript/Rust/Python clients, CLI metadata and docs inventories twice.
4. Compare both output trees byte-for-byte and require a clean git diff.
5. Lint OpenAPI with zero warnings and validate all strict schemas/positive/negative fixtures.
6. Compare every mounted public route and MCP tool with the exact Feature 011 action/version/digest and fail on mixed generations.

Record source SHA, registry/OpenAPI/catalogue/package digests and pinned tool/protocol versions.

## 2. REST conformance

Start the real API and Postgres test stack. For every operation ID, run the generated positive case and every declared validation/auth/authz/cap/domain/rate/dependency/internal error. Verify `application/problem+json`, request IDs, receipts, ETags/cursors and no secret canaries.

Run equivalent REST, MCP, SDK and CLI mutations with the same semantic input/idempotency key. Compare Feature 011 action ID/version/manifest digest, ActionRun identity/status/outcome, fingerprint, safe replay, provider/application dimensions and as-of evidence. Assert there is no Feature 020 receipt/run table.

For every browser-console mutation, prove the exact Feature 007 route-inventory entry, opaque HttpOnly cookie, raw Origin, exact Content-Type/CSRF behavior and `Cache-Control: private, no-store`. A session-shaped Feature 020 credential fixture must fail.

## 3. MCP reference-client proof

Follow only the generated `/docs/mcp` instructions from a clean client profile. Verify pinned `2026-07-28` negotiation, OAuth/resource metadata, tool discovery and one call in each enabled action class. Exercise `Mcp-Method` on every method and `Mcp-Name` on named calls. Refuse any tool omitted by the staged money boundary. Remove/mutate mirrored headers versus body/name and require 400 before the dispatch spy records a call. Exercise structured `input_required`/approval and Feature 011 task/subscription recovery without a Feature 020 task writer.

## 4. Webhook proof

Register an owned public HTTPS receiver, complete the signed challenge and select a test event. Verify raw-body Standard Webhooks signatures and the exact event-owner schema digest. Reject unknown/open branches and nested secret, buyer identity, raw evidence, evidence-upload and Feature 027 upload-id fixtures (least-data). Run the 100k event/attempt corpus with duplicate/reorder/outage/crash/restart and assert stable event IDs, bounded leases/queues, per-partition order, one logical terminal disposition and successful authorized DLQ replay.

Repeat registration and delivery against loopback, private, link-local, metadata, mixed DNS, mapped IPv6, redirect and DNS-rebinding fixtures; every case must fail closed without a network request to the protected target.

## 5. Confirmation proof

Register an exact HTTPS success destination and complete a real-rail protected purchased-Ever-Now flow. Before grant issuance, assert the unique Feature 010 operation/capture has provider `succeeded` and application `applied` with ledger refs, the Feature 011 ActionRun is complete and the Feature 012 consent receipt/package matches the same purchase/seller/environment. Capture `ever_now_confirmation` only in the first-party redirect and exchange once under the current authorized developer credential. Assert typed `paid|refunded|disputed`, pairwise seller-scoped buyer reference and non-secret historic refs. Forged return, setup/authorize, pending/unknown, capture reuse, missing consent, inadmissible/break/compensation, replay, expiry, cross-seller/account/environment attempts must create no grant or 200.

## 6. Sandbox isolation proof

Create only a `ever_now_test_` credential, load an approved deterministic scenario, run all public adapters and kill/restart the process at each reset fence while jobs are in flight. Continuously assert distinct database, queues, cache, object store, signing/KMS keys and provider account from production. Present each credential prefix to the opposite environment and require refusal before resource lookup; every stale generation must terminate after restart.

## 7. Release proof

Run independent 100k relation/query-plan corpora, MCP/client concurrency/backpressure and the approved-policy-referenced bounded soak. Protected acceptance must fail if any required provider/registry/real-Postgres/crash/soak lane is unavailable or skipped. Evidence verification must recompute one `ever-co/now` repository/run/source SHA across every job, dependency/artifact digest and decided approval gate, then reject wrong-SHA/foreign-run/pending-gate/omission controls. Publish immutable packages/registry metadata only after approval gates close. Query the official registry, download/resolve the named artifact or remote server, compare digests, and execute the public copy-paste guides in browser and reference client.

## Rollback

Disable the affected adapter/credential product/endpoint dispatcher through its existing reversible exposure gate; do not delete Feature 007 sessions, credentials, Feature 010 payment/ledger facts, Feature 011 ActionRuns, Feature 012 receipts, audit facts, delivery attempts, DLQ entries, confirmations or domain records. Re-serve only a projection compatible with every pinned dependency digest and preserve evidence of the failed release.

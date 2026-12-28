# Legal Publication and Transaction-Bound Consent Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Publish immutable verifiable legal packages and bind the exact applicable package and typed legal acts to every money/identity mutation before provider, domain, ledger, or outbox effects.

**Architecture:** Add one Rust T2 legal primitive and additive PostgreSQL model, consumed by the existing action layer, API, worker, CLI, and web app. Use a pre-provider consent transaction, idempotent payment-plugin invocation, and a post-success atomic account/domain/ledger/outbox transaction; no new service, broker, or parallel mutation path.

**Tech Stack:** Rust 1.98 edition 2024, axum 0.8, sqlx/PostgreSQL, serde/serde_json, sha2, utoipa/OpenAPI 3.1, existing payment/storage/plugin/outbox/worker boundaries, SolidStart/SolidJS, TypeScript 5.9, Vitest 4, Playwright 1.62, axe-core, cargo-nextest.

**Spec:** `specs/012-legal-publication-consent/spec.md`

## Global Constraints

- All product/counsel gates in the spec remain fail-closed; implementation may not convert draft prose into a ruling.
- Every money/identity mutation uses one server-side legal guard; clients, adapters, and plugins never select controlling entity/package/version.
- Consent-bound Feature 010 payment operation commits before provider I/O; an exact qualifying capture outcome precedes account birth; resulting application/domain/ledger/outbox effects commit atomically.
- Existing-account signed-out initiation creates no provider/domain/ledger/general-event effect beyond the generic mailbox-controlled login continuation.
- Purchased-time acceptance binds `end_at` and the exact post-slot window/refund/appeal disclosures; silence auto-releases, timely refusal auto-refunds immediately, and seller contest is a post-refund staff appeal.
- Post-slot abuse/counter-pressure thresholds remain disabled or fail closed until explicit product/counsel approval; no implementation task selects a number.
- Published documents, manifests, approvals, receipts, Feature 010 operation/provider observations, and historic correlations are append-only and non-cascade-deleting.
- PostgreSQL post-lock database time is authoritative; application and client clocks never authorize applicability or expiry.
- Browser, REST, assistant, and MCP are adapters over the same action contract and produce equivalent semantics.
- Legal UI and version history meet WCAG 2.2 AA and function without JavaScript.
- No separate legal service, broker, second event bus, direct provider call, or alternative identity/account implementation.
- Private signing keys, raw payment credentials, secrets, raw signed-out mailbox values, and unrestricted evidence never enter logs, repository, OpenAPI examples, or metrics.
- Scale tests seed at least 100,000 rows in every qualifying legal entity/table and assert bounded indexed plans.
- Do not enable real payment operations until all product/counsel gates including GATE-005 and rail-specific
  GATE-006, Feature 007/009/010 integrations, baseline inventory, canary, and rollback rehearsal pass.

---

**Input**: `spec.md`, `research.md`, `data-model.md`, `contracts/`, and the rulings and counsel decisions recorded as implementation prerequisites.

## Summary

Build legal publication as an immutable signed artifact pipeline, not as editable web copy. Build
transaction-bound legal evidence as a core admission invariant, not as a checkbox in one route. The
resolver derives entity/market/locale/audience/action applicability from trusted server facts, returns a
short-lived action-bound challenge, and commits a typed receipt before the first permitted effect.

External payment I/O is deliberately split from PostgreSQL:

```text
request adapter
    ↓
single action layer → legal resolver/guard
    ↓
TX-A: receipt + Feature007 action intent + Feature010 operation
      OR receipt + Feature007 unexecuted action intent + allowed login continuation
    ↓                                                            ↓
payment plugin worker                         terminal no-charge
    ↓
qualifying capture provider outcome
    ↓
TX-B: account birth + domain + ledger + transactional outbox
```

Publication and verification use the existing CLI and storage contract. Legal reads and acceptance
routes live in the existing API/web application. No runtime process is added.

## Technical Context

**Language/Version**: Rust 1.98, edition 2024; TypeScript 5.9

**Primary Dependencies**: axum 0.8, sqlx, serde, sha2, utoipa; SolidStart/SolidJS

**Storage**: PostgreSQL for metadata/evidence and existing storage provider for immutable canonical bytes

**Testing**: cargo test/nextest, sqlx integration tests, Vitest, Playwright, axe-core, JSON Schema validation

**Target Platform**: Linux hosted and trivially self-hosted deployments; one existing API/worker image

**Project Type**: Rust workspace with public web app and plugin adapters

**Performance Goals**: index-bounded resolution/receipt lookup at 100,000+ rows each; ≤10% p95 action-layer overhead versus locked no-provider baseline

**Constraints**: append-only evidence; no DB transaction across provider I/O; one action layer; private signer material external; WCAG 2.2 AA

**Scale/Scope**: all present and future money/identity mutation classes, four user surfaces, all supported entities/markets/locales, historic offline verification

## Constitution Check

### Pre-design gate

| Principle | Result | Evidence in design |
|---|---|---|
| I — Everything is a plugin | PASS | Legal admission is a T2 invariant; payment and storage remain replaceable contracts/plugins. Legal policy does not call Stripe directly. |
| III — Money path privileged | PASS | Legal guard precedes provider/domain/ledger/outbox; success domain+ledger+outbox remains one transaction; no provider call spans it. |
| IV — Stream never dependency | PASS | Consent and money use ordinary idempotent requests; SSE only receives committed outbox projections. |
| V — Measured performance | PASS | Query-plan assertions and 100,000-row seeded benchmarks are implementation gates. |
| VI — Spec first, approved | CONDITIONAL | Package is spec-first; unresolved rulings and counsel decisions explicitly block publication/provider enablement. |
| VII — Spec + docs + tests | PASS | Tasks include unit, contract, integration, E2E, accessibility, concurrency, failure-control, and rollback tests. |
| VIII — Self-hostable | PASS | Uses PostgreSQL, existing storage, and external signer configuration; no mandatory hosted legal service. |
| IX — One domain/action layer | PASS | Browser/API/assistant/MCP adapt one resolver and action contract. |
| IX-bis — No walled garden | PASS | No change to seller-link freedom; agent legal surface contains the same controlling disclosures. |
| X — Honest artifact | PASS | Confirmed facts, rulings, proposals, absent Feature 009/010 contracts, and unresolved legal questions are labeled. |

### Post-design gate

PASS subject to GATE-001..006, COUNSEL-001..009, and CROSS-SPEC-001..003. No complexity violation
requires a separate service or framework exception. The one proposed `crates/legal` primitive is justified
by crate-tier reuse across auth/API/worker/CLI and does not create a runtime service.

## Approval and Integration Gates

Implementation can begin in a no-charge development posture, but the following gates order execution:

1. Record product/counsel rulings as immutable, exact-digest decisions; never put privileged legal advice
   into general source comments or logs.
2. Reconcile Feature 007 canonical mailbox/login/session/account-proof interfaces.
3. Reconcile Feature 009's action inventory and post-success domain effects.
4. Reconcile Feature 010's payment-operation/outcome/application/idempotency facts and separately classify
   each rail's custody/flow-of-funds posture under GATE-006.
5. Approve canonicalization/signature/key custody and publication roles.
6. Approve launch entity/market/locale/document/act/retention/age/subprocessor matrices.
7. Approve exact post-slot window values and refusal/appeal abuse, evidence, restriction, escalation,
   and remedy rules; the 09:26 automatic release/refund/appeal ordering itself is already binding.
8. Only after implementation, rollback rehearsal, and rail-specific GATE-006 approval, enable real
   payment-operation dispatch for that approved rail.

Missing Feature 009/010 packages are a hard contract gate, not authorization to invent endpoints or rail
states.

## Project Structure

### Documentation for this feature

```text
specs/012-legal-publication-consent/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
└── contracts/
    ├── consent-receipt.schema.json
    ├── historic-verification-report.schema.json
    ├── legal-action-context.schema.json
    ├── legal-package-manifest.schema.json
    └── openapi-overlay.yaml
```

### Proposed implementation files

```text
crates/legal/
├── Cargo.toml
├── src/
│   ├── lib.rs                 # public types and error taxonomy
│   ├── canonical.rs           # exact canonical bytes/digests/action fingerprints
│   ├── publication.rs         # manifest completeness and signature verification
│   ├── resolver.rs            # trusted applicability resolution
│   ├── challenge.rs           # challenge issue/verify/expiry
│   ├── receipt.rs             # typed act validation and atomic receipt interface
│   └── verify.rs              # read-only historic verifier
└── tests/
    ├── canonical_vectors.rs
    ├── publication.rs
    ├── resolver.rs
    ├── receipt.rs
    └── verify.rs

crates/db/
├── migrations/<additive legal publication/evidence migrations>.sql
└── tests/legal_schema.rs

crates/core/src/
└── ports.rs                   # stable legal guard/action correlation interfaces if tier analysis requires

crates/api/src/
├── lib.rs                     # legal read/resolve/receipt routes; action-layer guard wiring
├── legal.rs                   # REST handlers over crates/legal
├── auth.rs                    # Feature 007-coordinated neutral signed-out/account-proof path
├── claims.rs                  # guard use; no legal policy
├── market.rs                  # guard use; no legal policy
├── profiles.rs               # identity/publication guard use
└── slots.rs                   # covered trust/money mutation guard use

crates/api/tests/
├── legal_contract.rs
├── legal_action_registry.rs
├── legal_failure_order.rs
└── signed_out_payment_oracle.rs

crates/worker/src/
├── main.rs                    # register existing legal/payment jobs
├── payment_operations.rs      # Feature 010-owned claim/reconcile/finalize integration
└── legal_integrity.rs         # scheduled read-only scan and metrics

crates/cli/src/
├── main.rs
├── legal_publish.rs           # offline canonicalize/approval/sign/verify workflow
├── legal_verify.rs            # history/export verifier
└── seed_legal.rs              # deterministic 100k performance corpus

crates/integration-tests/tests/
├── legal_money_ordering.rs
├── legal_surface_parity.rs
├── legal_concurrency.rs
└── legal_rollback.rs

apps/web/src/
├── lib/legal.ts               # one typed legal API client/model
├── components/legal-acts.tsx  # accessible, no default acceptance, no-JS-compatible controls
├── routes/tos.tsx
├── routes/privacy.tsx
├── routes/acceptable-use.tsx
├── routes/refunds.tsx
└── routes/legal/[kind]/[version].tsx

apps/web/tests/
├── legal-publication.spec.ts
├── legal-consent.spec.ts
├── legal-nojs.spec.ts
├── legal-accessibility.spec.ts
└── signed-out-payment.spec.ts
```

**Structure Decision**: `crates/legal` owns deterministic legal invariants without depending on API,
auth, ledger, providers, or product plugins. Existing binaries compose it. The database enforces reciprocal
relationships; adapters remain thin. If crate-tier validation shows the shared port belongs in an existing
lower contract crate, move only that interface—not resolver policy or a second implementation.

## Implementation Phases

### Phase 1 — Freeze authorities and contracts

- Ratify outstanding product/counsel matrices and reconcile Features 007/009/010.
- Turn the JSON Schemas and OpenAPI overlay in `contracts/` into executable validation fixtures.
- Define canonical document/manifest/action-fingerprint byte vectors and approved signature profile.
- Consume Feature 011's exhaustive mutation/action registry, add only the approved Feature 012 legal-policy
  projection, and preserve its negative control for unclassified routes, tools, worker transitions, and
  administrative commands. No second registry is created.

**Exit**: no placeholder/ruling ambiguity remains for the first launch package; provider dispatch remains
disabled.

### Phase 2 — Add additive database invariants

- Write failing catalog tests for every table, FK, unique/exclusion/check constraint, immutability trigger,
  role/grant boundary, and no-cascade rule in `data-model.md`.
- Add one or more additive migrations under the existing global migration lock.
- Prove upgrade from current schema preserves all rows and does not fabricate consent.
- Inventory pre-feature accounts/guest money/legal-less actions into an explicit report for product/counsel
  disposition; never mark them accepted.

**Exit**: schema tests pass; old writers cannot forge receipt/publication rows; rollback before activation is
additive and rehearsed against a disposable backup/restore.

### Phase 3 — Implement canonical publication and resolver core

- Build canonical byte/hash/action-fingerprint vectors first.
- Implement manifest completeness, exact approval-set validation, signature verification, key lifecycle,
  immutable storage re-read, applicability overlap, and post-lock DB-time resolution.
- Build CLI draft/approve/sign/publish/activate/withdraw/verify commands with dry-run and no-secret output.
- Add exact negative tests for placeholders, mismatched entity/locale/source translation, wrong key,
  overlapping rules, expiry, withdrawal, and concurrent activation.

**Exit**: a disposable, fully approved test package can be published, retrieved, independently verified,
withdrawn, and prospectively replaced without any money mutation.

### Phase 4 — Implement challenge and receipt guard

- Generate action-bound challenges from server-owned trusted context.
- Validate typed separate acts, challenge expiry after locks, action/idempotency fingerprints, operator
  principal/agent initiator, and privacy-minimized signed-out identity.
- Insert immutable receipts only through hardened functions and return original results on equivalent retry.
- Wire the guard into the exhaustive mutation registry before each first permitted effect.
- Preserve rights-respecting logout/privacy/support paths without manufacturing commercial consent.

**Exit**: forced failure at every guard statement produces zero downstream effects; all current mutation
entry points are classified and covered.

### Phase 5 — Integrate payment-qualified account birth

- Consume Feature 007 mailbox/admission/login/session primitives and Feature 010 provider state machine.
- Existing mailbox: commit legal evidence plus one unexecuted bounded Feature 007 action intent and generic
  login continuation only; keep synchronous behavior account-neutral and rate protected.
- New mailbox: commit Feature 010 payment operation; invoke provider from its worker; preserve orthogonal outcome/application states on ambiguity; after qualifying capture
  success atomically create account/proof plus Feature 009 domain, balanced ledger, and outbox effects.
- Add deterministic race barriers for duplicate actions, canonical mailbox variants, account birth, provider
  timeout/webhook/reconciliation, and finalization.

**Exit**: 10,000-event concurrency/control suite proves exactly-once effects and no oracle/no early account.

### Phase 6 — Publish all human and machine surfaces

- Replace hard-coded draft routes with immutable package-backed public HTML and version history for all four
  documents; keep version id/digest/entity/locale/effective dates visible.
- Add no-JS and JavaScript-enhanced accessible legal-act controls from one component.
- Apply the OpenAPI overlay and generate REST types/docs.
- Add assistant/MCP thin adapters that return exact package/act/challenge semantics and require operator
  confirmation/mandate evidence; never let model prose stand in for consent.
- Assert browser/REST/assistant/MCP canonical fixture parity.

**Exit**: four-surface parity and WCAG 2.2 AA E2E suites pass; public legal reads remain available with auth,
provider, worker, and SSE disabled.

### Phase 7 — Re-consent, privacy, retention, and historic verification

- Implement approved change classifications, notice evidence, challenge invalidation, and prospective
  re-consent without rebinding historical/in-flight idempotent actions.
- Implement approved age-evidence, privacy/subprocessor versioning, retention binding, legal hold, restricted
  export, and auditable destruction workflow.
- Bind each purchased slot's `end_at`, exact response-window policy, auto-release/auto-refund, and seller
  appeal disclosures to its purchase receipt; replace frozen refusal with mutually exclusive idempotent
  post-lock-DB-time release/refund and a post-refund appeal path.
- Implement offline verifier/export and online read-only integrity scans with deterministic reason codes.
- Add key rotation/compromise, package withdrawal, rollback, legal hold, erasure/pseudonymization, and large
  history tests.

**Exit**: 100,000-package/100,000-receipt offline verification is deterministic; rollback preserves all history.

### Phase 8 — Measure, canary, and enable

- Seed 100,000+ rows per qualifying table; lock query plans and baseline p50/p95/p99/throughput/error metrics.
- Run secret/privacy scans, mutation registry, unit/contract/integration/E2E/accessibility, concurrency,
  provider-failure, offline verify, and rollback rehearsal.
- Deploy schema/read paths and legal pages first with provider dispatch disabled.
- Canary resolution/receipt generation with fake provider; compare known/unknown oracle metrics.
- After explicit launch approvals, including GATE-006 rail-specific custody approval, enable one bounded real
  payment-operation cohort on an approved rail; verify receipts precede all
  provider/domain/ledger/outbox effects before widening.

**Exit**: `quickstart.md` evidence record is complete; product/counsel gates are recorded; rollback is immediately
available and does not alter history.

## Test and Failure-Control Strategy

Every money/trust test includes a control that can fail:

| Claim | Test | Required control |
|---|---|---|
| Guard covers all mutation paths | Generated route/tool/worker/admin registry comparison | Add an unclassified fake mutation; CI/runtime refuse it. |
| Consent precedes provider | Barrier records commit LSN/time and plugin invocation | Move invocation before commit in a test double; ordering assertion fails. |
| Existing mailbox is no-charge and no oracle | Paired known/unknown requests and DB/provider deltas | Return branch-specific copy/status or create fake intent; parity/delta test fails. |
| Account follows durable success | Provider states decline/ambiguous/success with barriers | Treat ambiguous as success; account-count assertion fails. |
| Domain+ledger+outbox atomic | Inject failure after each statement | Remove one transaction boundary; orphan assertion fails. |
| Package integrity | Canonical vectors and independent verifier | Flip each byte/field/key; verifier returns specific invalid reason. |
| Re-consent is prospective | Old/new/in-flight action matrix | Re-resolve historic retry; original-package assertion fails. |
| Accessibility | axe + keyboard/screen-reader/no-JS scripts | Pre-check waiver/remove label; automated/manual script fails. |
| Scale | Seeded query plan and latency/memory benchmark | Drop critical index in disposable DB; plan/latency budget fails. |

## Rollout and Rollback

### Rollout sequence

1. Add schema and read-only verifier with writers disabled.
2. Publish only approved immutable legal pages; keep Feature 010 payment-operation dispatch off.
3. Enable challenge/receipt with fake provider in development/stage.
4. Validate Feature 007/009/010 integrated state, oracle parity, reconciliation, and backups.
5. Canary real payment operations only after explicit approvals and verification evidence.

### Rollback mechanisms

- **Bad legal content/rule**: withdraw current applicability and prospectively activate a separately approved
  package; do not edit or delete historic artifacts/receipts.
- **Guard/application defect**: disable payment-operation dispatch and fail covered writes closed; public legal
  reads, login/support/privacy rights, verifier, and historic retrieval remain available.
- **Worker/provider defect**: stop claiming new intents; preserve pending/ambiguous state and reconcile with
  the same idempotency identity after repair.
- **Pre-activation schema defect**: roll application readers/writers back to the additive-compatible version;
  leave new tables intact and unused. Destructive down migrations are forbidden.
- **Signing-key compromise**: retire/revoke with approved effective metadata, stop publication, rotate through
  the approved ceremony, and preserve key history for verification.

## Complexity Tracking

No constitutional exception is requested. The new primitive crate is a code-organization boundary, not a
runtime service. The external signer/storage/payment implementations remain existing configured boundaries.

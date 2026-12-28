# Implementation Plan: MVP verification and release evidence gates

**Spec**: [spec.md](spec.md)

**Input**: Rulings D23/D24, the repository constitution, current CI and E2E harnesses, and the
Ever Now MVP verification audit at `ever-co/now@5263feda224a33de2a6a4f1d4c95f52aada4de44`.

**Approval gate**: This plan may be reviewed while the specification is Draft. Implementation MUST
NOT begin until the requirements checklist is approved and the clarification items are ruled.

## Summary

Turn Ever Now's existing two-job CI, local Playwright suite, full-market seeder, Lighthouse harness,
migration machinery, and provider contract into one immutable, fail-closed evidence pipeline. The
pipeline builds once from a clean SHA; all later jobs consume that artifact, emit schema-validated
evidence, and reconcile user-visible outcomes to database, ledger, asynchronous, provider, recovery,
and deployment facts. Existing checks are retained and progressively wrapped; no historical evidence
is relabelled as current and no unapproved numeric product threshold is invented.

## Technical Context

**Language/Version**: Pinned Rust workspace toolchain; Node.js/pnpm TypeScript/ESM as already locked by the repository.

**Primary Dependencies**: Existing Rust crates, Axum services, PostgreSQL, pnpm, Playwright,
Lighthouse, GitHub Actions, Docker/Compose, Stripe test mode/CLI for the external nightly lane.

**Storage**: Isolated PostgreSQL per stateful job; immutable GitHub Actions artifacts; container
registry for release images; backup destination selected by deployment configuration.

**Testing**: `cargo test`/targeted integration crates, Vitest, Playwright with retries zero,
Lighthouse three-run median, database plans and invariants, synthetic job-result mutation fixtures.

**Target Platform**: Linux CI runners and OCI containers; Chromium for blocking release E2E with
nightly Firefox/WebKit characterization; documented self-host Docker Compose.

**Project Type**: Rust/TypeScript web application monorepo with background worker and plugin architecture.

**Performance Goals**: Binding current gates remain Lighthouse performance >=98, accessibility
100, live-update CLS 0, and ruled byte budgets. All other numeric throughput/fan-out/cadence targets
remain characterization until approval.

**Constraints**: Exact artifact identity; no secret output; no stale build reuse; real PostgreSQL;
no silent skip; real-provider evidence labelled separately; all evidence deterministic and replayable.

**Scale/Scope**: D24 canonical power-law corpus (approximately 100k profiles, 5k tags, 250k claims,
500k bids plus event history), hot partitions, 1k/10k/100k characterization steps, and optional 10x
non-blocking headroom. The tag-count wording conflict blocks finalization of the canonical gate.

## Constitution Check

*GATE: Must pass before Phase 0 research. Re-check after Phase 1 design.*

| Principle | Plan treatment | Gate |
|---|---|---|
| Everything is a plugin | Evidence tooling observes plugin contracts and does not introduce cross-plugin runtime dependencies. | PASS |
| MIT/Apache-2.0 dependencies only | Reuse repository tooling first; any added dependency must pass `cargo deny`/JS licence policy before acceptance. | PASS |
| Performance and 100k corpus | Full count/skew validation precedes all blocking measurements; scoped results cannot become global claims. | PASS pending D24 wording clarification |
| Every page realtime | Route inventory, stream-down behavior, CLS, privacy, fan-out, reconnect and deploy soak are explicit workloads. | PASS |
| Money transactionality | Evidence reconciles domain + ledger + job + outbox in one state report and separately records provider state. | PASS |
| Self-host | Compose/app readiness, restart, migration, backup and isolated restore are first-class gates. | PASS |
| Definition of done | Root Spec Kit lifecycle, docs, unit/integration/E2E evidence and exact requirement trace are foundational. | PASS |
| No invented decisions | Unruled thresholds and D24 conflict remain clarification blockers rather than defaults. | PASS |

## Design

### 1. Immutable evidence envelope

Each job writes a fragment under an evidence directory keyed by feature and source SHA. A final
assembler validates the fragments against committed schemas and emits one manifest. SHA, image
digest, migration set, corpus, configuration posture, selected provider, and test cardinalities are
required fields; secrets and raw private identifiers are forbidden.

The first implementation should use small repository-owned Node/TypeScript validators because the
CI and performance harnesses already use ESM scripts. Runtime product code does not depend on them.

### 2. Build once, consume everywhere

`build-release` starts from a clean checkout and produces API, worker, web, migration/CLI, OCI image,
checksums, SBOM/provenance, and a build manifest. Stateful jobs create fresh databases but consume
only those binaries/images. Playwright global setup gains an explicit artifact mode and refuses its
current existing-`dist`/`target` fallback in release evidence mode.

### 3. Evidence layers

- `spec-docs-contract`: canonical discovery, lifecycle, stable IDs and trace completeness.
- `unit-contract`: deterministic arithmetic/validation and known-bad controls.
- `db-money-integration`: real Postgres, transactions, idempotency, concurrency, jobs/outbox/invariants.
- `e2e-auth-release`: production-shaped auth, browser journeys, state reconciliation, privacy.
- `perf-scale`: corpus/skew, actual plans, route inventory, Lighthouse/SEO, load/fan-out/cadence/soak.
- `rail-contract-pr` and `rail-nightly`: deterministic provider contract then real Stripe test mode.
- `self-host`, `migration-safety`, `backup-restore`, `deploy-verify`: operational continuity/adoption.

### 4. Fail-closed aggregation

The final job uses `if: always()` and inspects every required `needs.<job>.result`. It succeeds only
if each is the literal string `success`. A separate local unit fixture mutates one result at a time
to failure, skip, cancellation, timeout, missing and pending; every mutation must fail.

### 5. Progressive landing without false claims

Implementation lands in reviewable slices. Adding a job does not automatically make it blocking;
the evidence matrix records its current level. A lane becomes required only once it has a stable,
approved contract and known-bad control. Real-provider and deploy jobs may run on scheduled or
environment-protected workflows, but a launch cannot cite them until their current exact-digest run exists.

## Project Structure

### Documentation (this feature)

```text
specs/008-mvp-verification-gates/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
└── contracts/
    └── feature-evidence.schema.json
```

### Planned source and evidence surfaces

```text
.github/workflows/
├── ci.yml                         # retain existing jobs; decompose/compose blocking lanes
├── rail-nightly.yml               # protected real-provider evidence
└── restore-drill.yml              # scheduled/on-demand isolated restore

tools/
├── evidence/                      # schemas, validators, assembler, known-bad fixtures
├── ci/                            # job-specific orchestration and aggregate validation
├── measure.mjs                    # evolve into route/corpus/raw-run producer
└── preflight.sh                   # keep developer signal separate from release evidence

apps/web/e2e/
├── global-setup.ts                # explicit clean artifact/auth/full-corpus modes
├── release/                       # mandatory user-journey specs
└── evidence/                      # browser-to-state reconciliation helpers

crates/
├── db/tests/                      # real query-plan, migration and invariant evidence
├── integration-tests/tests/       # cross-plugin, jobs/outbox and money state
└── plugins/payments-stripe/tests/ # real provider contract through durable executor

deploy/ or compose files           # app + PostgreSQL self-host and readiness
docs/evidence/                     # operator contract and artifact format, never mutable results
```

**Structure Decision**: Evidence tooling stays outside product plugins. Product-specific tests remain
with the owning crate/app; cross-plugin and release-journey tests live in explicit integration/E2E
surfaces. Raw run outputs are CI artifacts, not repeatedly committed `latest.json` state.

## Delivery phases

1. **Contract**: approve clarifications, schemas, requirement trace and known-bad fixtures.
2. **Artifact truth**: clean build manifest; release-mode Playwright; fresh DB/auth posture.
3. **State truth**: DB/money/invariant/migration lanes and mandatory MVP journeys.
4. **Scale truth**: count/skew assertions, route/query inventory, three-run Lighthouse, SEO/load/fan-out/cadence.
5. **External truth**: durable provider executor contract and real Stripe evidence.
6. **Operational truth**: self-host, previous upgrade, restore, immutable deploy adoption and soak.
7. **Release truth**: exact-success aggregate and environment-protected promotion evidence.

## Complexity Tracking

No constitution violation is proposed. Multiple workflow lanes are required because they have
different trust boundaries, credentials, durations, and failure semantics; one monolithic job would
make skips, stale artifacts, and provider unavailability harder to detect.

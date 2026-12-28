# Purchased-Time Fulfilment, Recovery, and Reputation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Deliver one provider-truthful, restart-safe purchased-time lifecycle from win through access,
attendance/non-delivery, automatic post-slot settlement, appeal, recovery, and double-blind reputation.

**Architecture:** Add append-only fulfilment and reputation plugin facts with constrained current
projections. Route every mutation through Feature 011; external money through Feature 010; legal proof
through Feature 012; notifications/live reads through the transactional outbox. Keep legacy auction
columns as compatibility projections during an additive rollout.

**Tech Stack:** Rust workspace, Axum, SQLx/PostgreSQL 17, existing plugin/action/payment/ledger/outbox/
worker/storage/notifier contracts, TypeScript/SolidStart web, JSON Schema 2020-12, OpenAPI Overlay 1.0,
Vitest/Playwright/axe, cargo-nextest, deterministic fake payment rail plus protected Stripe Connect
Express test mode and a facilitated permanent-refusal control.

**Spec:** `specs/015-purchased-time-fulfilment-recovery-reputation/spec.md`

## Global Constraints

- Close remaining OWN015/COUNSEL015 gates with immutable approved artifacts before enabling affected
  behavior. Import Feature 012's exact applicable/published/accepted Connect Express package and counsel's retention decision
  checkout copy. Under D77, the facilitated rail remains built but permanently refuses every outward
  money call with a non-retryable mode-naming error; no gate or configuration can enable it.
- No task/deliverable/quality model, cross-plugin dependency, new service, direct provider/ledger/
  notification call, DB transaction over network I/O, float money, SQLite test, deletion, or inferred truth.
- Every absence/control claim has a known-good failing control. Every money/trust journey has real-
  Postgres deterministic, idempotency, concurrency, fault, browser, and provider reconciliation proof.
- Work in dependency order with Features 009–012; do not duplicate their seller, provider, action, or
  legal primitives. Feature 012 alone classifies legal changes and returns any successor package,
  receipt, and snapshot; Feature 015 never substitutes the currently published package. Preserve
  current source behavior until the corresponding compatibility gate flips.

---

## Phase 1 — Approval and Cross-Feature Contract Gate

Create a machine-readable gate registry for OWN015-001..002/004..008 as narrowed by D76–D79/D87/D89,
COUNSEL015-001..003, the payout-launch controls, imported FEATURE012-GATE-006 for Connect Express, and the closed D82 exact
Feature 011 capability dependency with approved
artifact digest, effective scope, signer/owner, and status. Make live lane configuration refuse boot/
enablement when a required gate is absent. Pin consumed Feature 009 seller/operator, Feature 010
operation/fact/reimbursement/break, Feature 011 action/authority/idempotency/staff, and Feature 012
legal snapshot/receipt contracts in cross-spec tests. Inventory current routes/jobs/columns and write
red tests for D79's 2h/24h/8h/12h boundaries and checkout-copy mismatch, pre-`end_at` response,
delayed-close backdating, body/continuation-authorized refusal,
frozen dispute, stale appeal eligibility, wrong-recipient/absent escrow notifications, anonymous private-slot
read, mutable status history, missing refusal-rate/evidence paths, and empty feedback/risk plugins.

**Exit evidence:** named gate failures; contract-schema fixtures; architecture import guard; mutation/
job inventory; reproducible red tests with known-good controls.

The drift suite also pins Feature 007/011's final continuation transport: purpose/path-separated HttpOnly
`ever-now-continuation-authority-v1`, private status `GET`, and empty same-origin resume `POST`. Any raw token/
request-binding-grant body or use of continuation as post-purchase party authority fails composition.

## Phase 2 — Additive Schema and Domain Contracts

Create core fulfilment/reputation contract crates and plugin manifests without plugin-to-plugin edges.
Add tables, constraints, append-only triggers, hardened decision functions, projection versioning,
idempotency/effect claims, indexes, and reciprocal correlations from `data-model.md`. Generate Rust and
  TypeScript contract types from the machine schemas; apply the complete OpenAPI overlay after Features
  011/012 and reject any owned public/admin action or submit schema missing from it.

Build empty, prior-release, mixed-version, interrupted, rerun, and rollback-read migration fixtures.
Import legacy slots only as proved/simulated/unresolved; quarantine legacy frozen disputes rather than
guessing their remedy.
The migration first proves `p_auction.slot(capture_ref)` uniqueness (quarantining duplicates), stores
the immutable D79/D89 policy/disclosure snapshot, and adds appeal-evidence/refusal-rate relations (per
D109, the appeal-evidence relation holds Feature 027 upload ids by value and no file column) with
counsel-gated retention plus D82 exact capability guards and a null suspension threshold.

**Exit evidence:** schema/constraint negative tests, migration matrix, projection rebuild equivalence,
no destructive DDL, and exact `EXPLAIN` plans on scale fixtures.

## Phase 3 — Provider-Confirmed Purchase Finalization and Private Access

Consume Feature 010 success facts through an internal Feature 011 continuation. Preserve its exact
internal `execution_state`/`provider_outcome_state`, API `state`/`provider_outcome`, `application_state`,
and continuation identity rather than a
Feature 015 payment lifecycle. Under one transaction, sample finalization database time after lock and
compare it to the concrete promised window. If it is late, require OWN015-008's exact consented-shift,
fail/compensate, or bounded automatic-shift authority; until selected, fail closed. A shift preserves duration
and obtains Feature 012's returned authority over the effective interval before creating purchased time/
generation/lifecycle origin/legal+money correlations, access/intro notification
intents, audit, outbox, and idempotent outcome. Add private access instruction versioning and party/
operator authorization. Replace unsafe anonymous slot detail with safe public/private projections.

Wire browser/REST/assistant/MCP reads to one contract. Add no-JS and accessibility-safe timelines,
timezone rendering, truthful money states, and operator notifications.

**Exit evidence:** exact replay/changed-key/concurrent and delayed-close finalization with before/at/after
promised-start tests across all three gated treatments, no silent shift or expired response gate,
cross-party/anonymous concealment, provider-before-domain ordering, notification failure
independence, and surface-parity fixtures.

## Phase 4 — Lifecycle, Cancellation, Reschedule, and Evidence

Implement shared-dispatch actions for access acknowledgement, buyer/seller cancellation, reschedule
propose/accept/decline, due start/end eligibility, and evidence submission/correction. Use post-lock DB
time, immutable generations, server-issued effects, due-job leases, and policy gates. Connect approved
cancellation remedies to Feature 010 while keeping seller recovery separate.

Before reschedule acceptance, call Feature 012's legal-authority interface with the frozen proposed
action. Persist only its immutable change-classification and controlling package/manifest/receipt/
successor-snapshot references. Feature 015 never generates legal artifacts or looks up “current” legal
configuration as a substitute.

Implement typed evidence verification for parties and agent heartbeats, interval coverage, conflict/
partial/unresolved classification, storage/privacy access, and retention-policy references. No money or
reputation consequence activates from classification until its gate closes.

**Exit evidence:** before/at/after start/end, cancellation/reschedule/evidence races, revoked agent/
stale generation, proof replay/signature/sequence/privacy tests, and zero task/quality schema fields.

## Phase 5 — Automatic Refund, Release, and Appeal

Replace legacy freeze semantics with one hardened economic-decision boundary. Compute D79 exactly from
the immutable purchased duration and verify the Feature 012 checkout disclosure digest. Implement in-window legal
buyer refusal from a current Feature 011 credential resolution only—never body identity, guest state, or
an acquisition/payment/action continuation—→ one full-charge-including-fee Feature 010 `refund` with
immutable capture source correlation and deadline silence → release continuation. Render
separate evidence for domain decision recorded, operation requested, provider dispatch, provider-confirmed
fact, and application, using Feature 010's orthogonal operation execution, provider outcome, application,
and continuation truth. No copy says money moved before provider confirmation plus application. Count
each refusal once in the rolling completed-purchase rate while the suspension threshold stays null.
Add the seller's 72-hour post-refund appeal with D87's private free text plus URL-as-given/timestamp
records and, under D109, evidence files referenced by Feature 027 upload id by value (a proposal awaiting
approval). Every assertion remains unverified; this feature builds no file/media envelope, linked-content
fetch, proxy, preview, storage, scanning, hashing, or verification adapter of its own. Add seller-safe
append-only status, counsel-gated URL/text retention state, and a staff/risk view gated by a D82
capability. Every appeal outcome
is non-money. Every release/resolution/refund/appeal transition writes exact `escrow.*` outbox intents;
appeal outcomes target the immutable appealing seller and all copy follows the verified money rung.

Inject failure before/after every DB statement/provider call, duplicate/reorder/miss webhooks, kill/
restart workers, and race refusal/confirmation/release/cancel/no-show/payout. Migrate existing frozen
rows only under an approved, provider-inspected runbook.

**Exit evidence:** exactly one economic decision/provider key/ledger fact and refusal-rate contribution;
no frozen normal path; buyer obligation survives refund failure; appeal/evidence cannot create or alter
money; 72-hour boundary, counsel-gated retention, and D82 capability matrices; full historic correlations.

## Phase 6 — Reviews, Linkage, Moderation, and Public Reputation

After OWN015-005, implement transaction eligibility, one submission per direction, concealed drafts,
mutual/deadline reveal, moderation dispositions, and public/profile projections. Implement D57 narrow
linkage through owning risk/payment evidence, zero weight without money effect, explanation/appeal,
append-only correction, and idempotent recompute. Implement D10 expungement projections—including
archives—only under approved legal authority.

Guard all assistant/notification/API side channels. Add browser/REST/assistant/MCP parity, agent operator
attribution, accessibility, and no-JS submissions. Keep unapproved edit/reply/scale/weight/sanctions absent.

**Exit evidence:** drive-by/early/duplicate/linked/collusive/self-operated-agent/reveal-race tests,
hidden-content leak scan, correction/recompute proof, and archived projection verification.

## Phase 7 — Recovery, Notifications, Observability, and Operator Tools

Implement leased continuations, bounded retry classes, Feature 010 provider inspection/reconciliation,
recovery cases, cursor-bounded (maximum 100) safe staff/finance read views, and separately authorized
remediation. Each response has at most one top-level payment-operation identity and bounded safe
diagnostics. Provider object/
reference/locator ids remain in Feature 010's protected evidence store and never enter Feature 015
requests, public/admin views, telemetry, or fixtures. A resolved recovery case uses a strict outcome
variant backed by re-verified owning facts. Register every required `escrow.refusal_*`,
`escrow.refund_*`, `escrow.release_*`, and `escrow.appeal_*` Novu/Resend/in-app intent with truthful
money wording, exact window/times, append-only queued/accepted/
delivered/failed delivery evidence, operator delivery, deduplication,
and critical-preference rules. Add safe metrics/traces/audit and alerts based on measured baselines.

**Exit evidence:** poison/fairness/lease-expiry/restart/rolling-replica tests, notification at-least-once
dedupe, provider/domain/ledger break drill, secret/privacy scan, and least-capability operator access.

## Phase 8 — Deterministic Scale, E2E, and Release Control

Generate 100,000+ rows for every qualifying relation with clustered deadlines and adversarial states.
Benchmark current/history queries, due sweeps, provider reconciliation, review reveal/linkage recompute,
projections, verifier, and the global ledger ceiling. Report p50/p95/p99, throughput, plans, lock/lease
contention, memory, and backlog recovery under steady, boundary spike, process loss, and rolling replica.

Run complete human/agent browser/API/MCP E2E against real Postgres and deterministic fake rail, plus a
protected real-provider lane that executes a known-good Connect Express capture→refund→provider
confirmation→Feature 010 application/ledger→webhook-loss/replay chain and a facilitated outward-call
permanent-refusal control. Mutation controls must fail on skipped/pending results or missing selected
lane, credentials, legal authority, or cleanup. Rehearse additive rollout, lane-by-lane disable, old-reader rollback,
provider reconciliation continuity, offline historic verification, and forward recovery. Record exact
artifacts/digests without enabling unresolved gates.

**Exit evidence:** SC001–SC024 matrix, contracts/ID/checklist validation, scale report, protected-provider
report, accessibility/privacy/security reports, and signed rollout/rollback decision.

## Implementation File Map

| Concern | Intended location (coordinate before changing overlapping feature work) |
|---|---|
| Core contracts | `crates/contracts/fulfilment`, `crates/contracts/reputation` |
| Plugins | `crates/plugins/fulfilment`, `crates/plugins/feedback` (replace scaffold), `crates/plugins/risk` integration through contracts/events |
| Schema/migrations | Plugin-owned migrations registered through `crates/plugin-api/src/migration.rs` and `crates/db/src/migrate.rs`; reciprocal core correlations where owning tables live |
| Shared actions/API | Feature 011 registry/dispatcher plus resource routes in `crates/api/src/slots.rs` and generated OpenAPI |
| Workers/recovery | `crates/worker` continuation handlers consuming Feature 010/011 contracts |
| Web | `apps/web` (`@ever-now/web`) dashboard purchased-time routes/components and shared generated client/types |
| CLI/admin | Read-only verifier/recovery reports first; mutations only after named capability gates |
| Tests | Plugin/unit, real-Postgres integration, API contract/security, worker/fault/scale, web Vitest/Playwright/axe |

## Verification Commands

Commands are targets for implementation; exact package names must match created manifests:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo nextest run --workspace
pnpm lint
pnpm typecheck
pnpm test
pnpm --filter @ever-now/web exec playwright test --project=chromium
cargo test -p ever-now-integration-tests --test fulfilment_scale --release -- --ignored --nocapture
node tools/check-crate-tiers.mjs
node tools/check-core-purity.mjs
```

Before any completion claim, also validate every JSON/YAML contract, gapless FR/SC/T/CHK IDs, all
unchecked boxes, scope-only diff, real Postgres/provider reports, and rollback evidence.

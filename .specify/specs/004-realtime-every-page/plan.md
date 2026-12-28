# Implementation Plan: Replica-safe realtime on every page

**Spec**: [spec.md](spec.md)

**Input**: feature specification in `.specify/specs/004-realtime-every-page/spec.md`.

## Summary

Replace the single-consumer/process-local correctness assumption with commit-visible PostgreSQL
broadcast to every API replica, while keeping the outbox canonical. Seal a public event policy that
classifies both topic and payload, add per-topic replay/resync continuity, make stream ownership and
drain explicit, preserve chronological coalescing, and verify the actual multi-replica topology
under deterministic failure and measured load.

No new mandatory service is introduced. The current poller/marker remains gated and reversible
during adoption.

## Technical Context

**Language/Version**: workspace-pinned stable Rust; TypeScript/JavaScript client under the existing
pnpm toolchain.

**Primary Dependencies**: axum, tokio, tokio-stream, sqlx/PostgreSQL, serde/serde_json, tracing;
existing SolidStart/SSR and browser patcher.

**Storage**: existing PostgreSQL transactional outbox and canonical snapshot/read-model queries.

**Testing**: Rust unit/integration tests, real-PostgreSQL multi-process tests, Vitest, Playwright,
release-artifact fan-out/load/soak harness with known-bad controls.

**Target Platform**: Linux containers; multiple API replicas behind Kubernetes ingress; one-command
self-host remains app plus PostgreSQL.

**Project Type**: Rust workspace web service plus SSR/browser client.

**Performance Goals**: approved Spec 008 connection, p95/p99 commit-to-wire latency, resource,
reconnect, cleanup and soak thresholds. Until approved, runs are characterization only.

**Constraints**: every page live but fully readable with stream down; money actions never ride the
stream; no anonymous identity disclosure; bounded memory/channels/connections; no new mandatory
broker; exact release artifact and D24 corpus for claims.

**Scale/Scope**: production replica count; up to 32 topics per admitted connection; D24 corpus; hot
and high-cardinality cold topics; thousands of connections in the verification profile; exact
numeric launch capacity remains an approval gate.

## Constitution Check

| Principle | Gate |
|---|---|
| I — plugins | Owning plugins declare versioned product schemas, topic grammars and state keys through the lower-tier manifest; realtime owns generic sealed enforcement/transport only. No plugin sibling/upward dependency. |
| II — licences | Prefer existing PostgreSQL/sqlx/tokio capabilities. Any new crate passes `cargo deny`; no broker is added. |
| III — money | Domain/money/outbox commit atomically; streams carry consequences only. No money command or float crosses the lane. |
| IV — realtime | Multi-replica delivery/resync, stream-down honesty, bounded fan-out and no pointer reorder are explicit. |
| V — measured performance | Exact topology/corpus/raw samples and configured thresholds; no empty/single-hub performance claim. |
| VI — spec first | This package is a draft; route, transport, compatibility and threshold decisions come before code. |
| VII — done | Deterministic unit, real-DB, two-process, browser, privacy, failure, load and soak controls are tasks. |
| VIII — self-host | PostgreSQL remains the only mandatory supporting service. |
| IX — one action layer | Realtime observes committed facts; it does not add a second action/money path. |
| X — honesty | Existing substrate and unbuilt/unsafe claims are separated; no `✅` from adjacency. |

**Pre-research gate**: PASS as a draft. Approval and numeric thresholds remain open.

**Post-design gate**: PASS with the no-new-service PostgreSQL wake-up decision, sealed public
policy, explicit gap behavior and additive legacy gate. Implementation cannot be called released
until checklist open items close.

## Architecture

```text
plugin/domain action
  └─ transaction: state + ledger/effects + domain outbox row
       └─ bounded snapshot effects: stats/global, boards/derived, exact seller topic (≤1 each)
       └─ COMMIT (rollback emits nothing; realtime pressure cannot reject the action)
            └─ retryable broadcast publisher transaction
                 ├─ classify + durable issue or id-only pg_notify(event_id)
                 └─ broadcast + legacy compatibility checkpoints
                      ├─ replica A listener ─ fetch ─ sealed policy ─ topic coalescer ─ Hub A ─ SSE A
                      ├─ replica B listener ─ fetch ─ sealed policy ─ topic coalescer ─ Hub B ─ SSE B
                      └─ replica N listener ─ fetch ─ sealed policy ─ topic coalescer ─ Hub N ─ SSE N

listener gap / initial cursor gap / replay truncation / graceful drain
  └─ sys.resync ─ canonical route snapshot(s) ─ per-topic cursor vector ─ live merge/dedup
```

### Delivery boundary

1. `OutboxWriter` inserts only the canonical row (including schema version) in the domain/effects
   transaction; it never calls `NOTIFY`.
2. A separately committed, bounded publisher claims canonical rows from old or new writers,
   validates topic/payload contract, and either records durable recovery state or calls
   `pg_notify` with the opaque id. Queue-full failure retries this transaction only.
3. PostgreSQL releases a successful publisher notification to every connected replica listener.
4. A listener fetches the row by id. Missing/malformed rows produce continuity failure, not an
   invented event.
5. The immutable host-composed policy returns `Public`, `Private`, or `Unclassified`. Only `Public`
   enters the bounded per-topic pre-fanout coalescer and local hub. Private consumers keep reading
   the full row through their own durable marker.
6. Legacy polling is behind an explicit mutually exclusive mode and remains available as a
   data-preserving degraded rollback until the broadcast soak is accepted. In multi-replica mode it
   cannot claim continuous/current realtime; clients are forced through resync/snapshot honesty.

### Subscribe/replay/live ordering

1. Validate request, proxy trust, topic grammar, protocol and AEAD cursor vector; acquire connection
   and handshake/replay permits before database work.
2. Subscribe to every local topic **before** querying replay.
3. Decrypt/validate each cursor with topic+protocol associated data, replay durable rows after its
   internal source position within bounded row/byte/time limits, and never expose raw sequence.
4. If history/cursor/epoch cannot prove continuity, emit `sys.resync` instead of partial current.
5. Merge buffered live events and discard internal source positions at/below the cursor before wire
   serialization; the client stores opaque cursors and does not compare source sequence.
6. Return the owned stream. Response closure cancels the pump even with no events.

### Public policy

Current dynamic field builders become crate-local test helpers only. Owning plugin manifests declare
versioned exact committed/public schemas, typed topic parsers, snapshot class and canonical state-key
projection. The host validates them before any effect and seals one immutable registry; generic
realtime code enforces it. Unknown/private outcomes do not enter the public hub or count as
successful public dispatch; failures create durable bounded recovery state.

Derived route fields use typed invalidations rather than guessed deltas. Stats uses singleton
`stats/global`; composed board fields use one bounded `boards/derived` fact instead of an unbounded
tag reverse lookup inside money work; seller-market changes use the already-known exact seller
topic. Current board snapshots contain exact-board plus derived cursors. The singleton's broader
refetch amplification is measured, not hidden in the domain transaction.

Historical boards stop calling current enrichment. A bounded versioned launched-locale registry,
durable invalid-legacy-locale issues and per-day scope catalog define exactly which human/agent
manifests must exist, so valid empty, unsupported, unresolved and missing capture are distinguishable.
A database capability function takes the shared cutover key before returning UTC scope time; source-
table triggers reject old/wrong-generation writers once enforcement activates. Compatibility mode
allows rolls but publishes no complete archive or locale activation. One effective-locale projection
feeds all mutable/archive values and digests, with public exact/mapped/excluded quality. The existing worker acquires the
exclusive session form before midnight, holds it across the boundary, and performs one atomic
catalog/manifests/rows `INSERT … SELECT`.
Only this proven cutover may be `day_close`; delayed/startup or missed-lock recovery is explicitly
`late_recovery_capture`, never backdated, while pre-feature days are `activation_capture` unless the
owner supplies stronger history. Missing/inconsistent archive data makes only archive readiness and
the affected endpoint unavailable/stale, alerts, and stays visibly weaker after recovery.

Route truth includes empty mutable states and non-page resources. Valid unclaimed tags subscribe to
their predictable human/agent board topics plus derived state; registered/profile-only unlisted
sellers subscribe to their seller topic. Completely unregistered handles remain a pending owner
split rather than allocating arbitrary topics. OG PNGs and counted redirects have one-shot exact
contracts without SSE. `/daily` uses exclusive default-90/max-100 pagination: only its newest page
expires at UTC rollover and anchored older pages are immutable.

### Operations and rollback

- `/readyz` reports `app_ready`, `realtime_ready`, mode and continuity separately; its HTTP status is
  driven by app/DB/migration readiness so a realtime rollback does not remove ordinary HTTPS/API
  traffic. `/rt/sse` independently refuses when realtime is not ready. Release gates require both.
  `/healthz` remains liveness only.
- Any pending public-delivery issue makes realtime readiness false and resyncs/refuses anonymous
  clients until audited resolution; healthy listener/publisher state cannot hide the gap.
- Drain flips readiness before stream closure and sends jittered `sys.drain`/`sys.resync`.
- Config selects `broadcast` or legacy `poll` mode; exactly one may be active. Broadcast is the only
  release-ready multi-replica mode. Legacy rollback changes the flag/image, not data, leaves
  existing outbox columns intact, advertises `app_ready=true`, `realtime_ready=false`/degraded and
  forces snapshot/resync rather than pretending replica fan-out works. Broadcast advances the
  legacy checkpoint. A rollback drains first or performs the bounded insert-blocking,
  snapshot-covered checkpoint cutover; it never republishes the broadcast-era backlog.
- Metrics and evidence are additive and secret-safe.

## Project Structure

### Documentation (this feature)

```text
.specify/specs/004-realtime-every-page/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── route-coverage.md
└── contracts/
    └── openapi.yaml
```

### Source code (planned, not authorized by this docs branch)

```text
crates/core/src/ports.rs                         # emitted event contract boundary
crates/plugin-api/src/{manifest,effect}.rs       # producer declarations/refusal
crates/db/src/{outbox,outbox_source,realtime}.rs # notify/listen/fetch/replay ports
crates/db/migrations/                            # additive capability/triggers/locale issues/catalog/archive
crates/realtime/src/{public,listener,hub,coalesce,metrics}.rs
crates/api/src/{sse,health,shutdown}.rs
crates/worker/src/                               # UTC-close archive capture/recovery
crates/api/tests/                                # socket/admission/lifecycle contracts
crates/integration-tests/tests/                  # real DB + two-replica proofs
apps/web/src/live/patcher.js                     # cursor/resync/stale handling
apps/web/e2e/                                    # release-built browser proofs
tools/realtime/                                  # multi-replica load/failure/soak harness
.github/workflows/ci.yml                         # required exact-artifact lane
```

**Structure Decision**: extend the existing crates and browser patcher. No new service, application
or upward plugin dependency is introduced.

## Implementation phases

1. **Truth and contracts (after approval)**: land failing controls for multi-replica loss,
   reconnect loss, chronological entity coalescing, arbitrary projection/topic leakage and idle
   cleanup; declare producer event contracts and the wire contract. Before approval, Phase 1 is
   read-only evidence capture and documentation only.
2. **Canonical policy**: seal projector/topic parsing, exact payload tests, private/unknown recovery
   outcomes and host declaration enforcement.
3. **Replica broadcast**: fail-open committed-row publisher, id-only NOTIFY, listener on every
   replica, fetch/project/pre-fanout coalesce/local publish, continuity state and legacy checkpoints.
4. **Continuity**: per-topic/scope cursors, subscribe-before-replay merge/dedup, derived-route
   invalidations, web-first/API-second activation, snapshot resync and client stale/as-of behavior.
5. **Lifecycle and pressure**: connection leases, idle closure, pruning, admission, trusted proxy,
   readiness and graceful drain.
6. **Route truth**: every mutable and empty state, all-time state, paginated history, OG/redirect
   resources, UTC rollover, open-to-frozen dated transition, mixed-version writer enforcement,
   bounded locale catalog/invalid legacy evidence and immutable writer-barrier day-close archive
   with immutable source-fact lineage, revisioned compare-and-set correction, evidence-bearing empty
   results, complete readiness state and honest late/activation/mapping-correction provenance.
7. **Verification**: two-process real-DB/browser failure matrix, hot/cold/slow/storm/roll/soak load,
   raw exact-artifact evidence and CI aggregate.

## Complexity Tracking

| Concern | Why needed | Simpler alternative rejected because |
|---|---|---|
| PostgreSQL listener per API replica | Broadcast to every process without a new service | Global poll/marker is competing-consumer; singleton/sticky sessions do not reach every local hub. |
| Per-topic cursor vector | One connection subscribes to many independently sequenced topics | One `Last-Event-ID` cannot represent multiple topics. |
| Explicit resync state | PostgreSQL notifications and process memory are not durable continuity | Treating reconnect as current silently loses facts. |
| Producer event declarations plus sealed policy | New event types/topics must fail closed and be reviewable | A hand-maintained allowlist plus public builder cannot enforce future coverage or identity safety. |

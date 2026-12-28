# Implementation Plan: Embedded Assistant, Conversations and Voice Boundary

## Technical context

- Rust/axum workspace, SQLx/Postgres, plugin host, outbox and shared realtime hub.
- SolidStart public/dashboard surfaces and `packages/shell/shell` scaffold.
- Assistant plugin scaffold: `crates/plugins/assistant`.
- Provider contract/adapter scaffolds: `crates/contracts/model-gateway`, `crates/plugins/model-openrouter`.
- Canonical action/authority and public developer contracts are owned by Features 011 and 020.
- Canonical package location: `specs/021-assistant-conversation-voice`.

## Boundary checks

- The model is a proposal engine, never an authority principal.
- Assistant, gateway and OpenRouter adapter remain separate crates/plugins.
- The assistant consumes canonical read projections and action registry; it owns no marketplace truth.
- Money handoff is absent until the exact Feature 010 `PaymentOperation` + Feature 011 `ActionRun` reciprocal port exists.
- No new standalone service is assumed. The WS endpoint and orchestration attach to the Rust backend; split only with measured evidence.
- Feature 021's v1 routes, frames, bundles and configuration carry no audio parser, mic, draft reducer, STT adapter or voice flag (FR087). D109 allows voice messages and file attachments in the assistant chat (and dispute evidence and profile media); voice is Feature 028 with its own protocol/API revision, and the compile-time placeholder is there (Slice H). Attachments reach Feature 021 only as Feature 027 upload ids (FR119).
- Numeric model, budget, retention and voice policies remain config approval gates.

## Delivery slices

### Slice A — Contracts and fail-closed feature flags

Define seven strict schemas with named positive and negative fixtures, all run by `contracts/validate-contracts.cjs` (T010): conversation lifecycle, text protocol, F011-manifest preview, retrieval snapshot, export/redaction lifecycle, integer-micros gateway accounting and exact release evidence. Import the exact F007 admission and F011/F012 response shapes, add digest drift checks, approval-gate validation and voice/money absence manifests.

### Slice B — Server-rendered shell

*Narrowed (D105).* Implement the three-zone shell for signed-in readers — desktop/tablet/mobile geometry, real textarea, intent-only loader, prefetch rules, fixed session slots and keyboard controls — and keep the signed-out absence built on `develop` (`dc7edd7`): no assistant markup, no grid column, no assistant stylesheet bytes on a signed-out route. A cached shell never serves one audience's assistant markup to the other. Route-manifest (signed in and signed out, D105), no-JS, lost-keystroke, CLS/LCP and axe tests ship in the same slice.

### Slice C — Read-only conversation core

Add Feature 007 account conversations, text-only WebSocket protocol, idempotent append/resume, strict retrieval snapshots/citations, deterministic fallback search and redacted tool traces. A request with no Feature 007 session is refused before lookup. *Withdrawn (D105): the separate hashed current-visit guest envelope and its non-authorizing carrier.*

### Slice D — Model gateway

Add provider-neutral attempts, integer-micros/currency reservations, durable generation leases, explicit send/accept/stream/terminal/reconcile crash phases, cancellation, ordered approved fallbacks, data/privacy policy and circuit breaker. Wire OpenRouter only after OG021-01 closes; otherwise the protected lane proves zero dispatch.

### Slice E — Authenticated history and lifecycle

Add stable cursor list/reopen/new/export/delete after Feature 007/012 reciprocity. *Withdrawn (D105): "guest history and merge remain absent until OG021-04"; OG021-04 is closed and there is no guest design.*

### Slice F — Non-money previews and confirmations

Mount only OG021-07-approved actions whose Feature 020 entry and Feature 011 manifest digests match. Generate UX-only previews keyed by exact action id/integer version/manifest digest. The empty-form web control delegates to Feature 011's dispatcher and returns exact `ActionRun`/action/legal problems; F021 stores only the run reference.

### Slice G — Money reciprocal blocker

Keep HTTP, WebSocket, registry and DB money-handoff shapes absent. Add `DEP021-010-01` drift/absence tests against Feature 010 `PaymentOperation` and Feature 011 `ActionRun`. A later slice requires reciprocal owning contracts; F021 cannot invent an intent or terminal status.

### Slice H — Voice absence in the v1 surface

Voice is Feature 028 (D109), which holds the placeholder. Route, dependency, bundle and browser absence tests plus mutations forbid mic/audio/parser/STT/TTS work in Feature 021 outside Feature 028's declared modules.

### Slice I — Scale and release evidence

Seed 100k messages plus marketplace corpus, run indexed pagination/concurrency/injection/browser/performance matrices, execute known-bad mutations, then seal exact-SHA evidence.

## Data and transaction strategy

- Proposal P-021-04 places every table below in a `p_assistant` plugin schema (D70); proposal P-021-03 keeps spend there as integer micro-USD, never on the ledger.
- `assistant_conversations`: immutable scope kind/id; mutable lifecycle/title/last sequence under account guard.
- `assistant_messages`: append-only `(conversation_id, sequence)` with client idempotency uniqueness.
- `assistant_tool_calls`: proposal/validation/result state, registry digest and redacted arguments.
- `assistant_action_previews`: scoped single-use opaque id, exact F011 manifest projection, target generation, expiry and confirmed ActionRun reference.
- `assistant_model_attempts`: one row per provider attempt, dispatch phase, integer cost micros/currency/scale and no raw prompt by default.
- `assistant_cost_reservations`: currency-specific integer-micros reservation, generation lease, ambiguity/reconciliation state and exactly-once close.
- `assistant_retrieval_snapshots/citations`: immutable source versions used for an answer.
- Deletion tombstones hide data immediately while Feature 012's policy workflow completes physical/provider deletion.
- Tool effects and outbox facts commit in the owning domain transaction; assistant rows only reference receipts.

## Transport strategy

- HTTP owns conversation list/get/export/delete, preview reads and the empty-form web confirmation control.
- One same-origin WebSocket admitted by exactly one F007 session owns message frames, acknowledgements, tool status, preview status, token deltas and resume; it has no confirm/money/audio frame. *Withdrawn (D105): admission by an F021 guest envelope.*
- Every frame carries protocol version, connection id, conversation id, client frame id and sequence/ack where applicable.
- Client→server frames are idempotent. Server resumes from durable monotonic sequence and never uses delivery as commit evidence.
- The shared hub may multiplex server events; assistant frames never expose cross-account topics.

## Retrieval strategy

- Canonical action projections are queried live for volatile facts.
- Repository-controlled docs/legal sources are published into a versioned source registry with digest, effective time and revocation marker.
- Answers store the exact snapshot/citation ids; revocation blocks new use but retains audit provenance.
- Deterministic search remains available without model/provider and returns the same projection links.

## Security and privacy strategy

- Third-party marketplace text is data in typed blocks, never system/tool instructions.
- Registry allowlists and Feature 011 authorization are structural controls; prompt wording is defense in depth.
- Safe markdown, controlled links, bidi/invisible normalization and bounded content apply before context/render.
- Provider keys and internal prompts never enter browser, trace or export.
- Integer-micros budget reservation occurs before dispatch and closes exactly once through durable leases, including crash/cancellation/provider-ambiguity recovery.
- Default telemetry stores metadata/digests, not raw content.
- Audio bodies are rejected before buffering while voice is disabled.

## Test strategy

1. Schema + fixture strictness, including additionalProperties rejection.
2. Rust unit/property tests for normalization, idempotency, cursor and preview determinism.
3. Postgres integration tests for scope isolation, cost races, append/resume and delete lifecycle.
4. Protocol conformance with disconnect/reconnect/reorder/duplicate frames.
5. Known-bad injection, stale preview, cap bypass, ambiguous timeout and secret leakage controls.
6. Browser no-JS, pre-runtime typing, IME, responsive sheet, checkout coexistence and axe.
7. 100k-message history plus 100k marketplace corpus performance evidence.
8. Voice route/parser/mic/dependency/bundle/provider negative proof and mutation controls; no future-audio fixture.
9. Protected real OpenRouter lane when OG021-01 is approved, otherwise a zero-dispatch fail-closed lane that cannot be skipped/pending.
10. Exact-dependency/decision/applicability digests, one implementation SHA, package fingerprint and real Chromium/Firefox/WebKit artifacts.

## Ruling reconciliation and switch-on prerequisites

The engineering choices this plan leans on are proposals P-021-01–P-021-16 in `spec.md`, awaiting a decision. Nothing that adds a migration or an API surface merges before this package is approved.

No environment switches model dispatch on until every one of these holds, and each is a named dependency of the send path:

1. The deterministic degrade (FR045) passes for a used-up day, an open breaker and no zero-retention endpoint for either model, with zero provider calls (T124, T172).
2. OG021-01 has its approval: D104 plus a ruling on hosts and provider order, with a routing config digest (T163–T167).
3. OG021-02's budget config digest exists and the moderation screen is proven off the assistant's bucket (T168–T170).
4. Assistant traffic is proven, on the real zero-retention upstream, unable to rate-limit the moderation screen. A separate key (proposal P-021-16) is not by itself that proof, because both routes reach Luna's single upstream (T164).
5. The sub-processor disclosure covers every host the routing can reach (T166).
6. The chat-text canary passes with a control per sink, and the approval-gated Postgres bind-parameter logging change is approved, made and proven with a forced slow assistant statement. An empty csvlog search is not a substitute (T174, T177).

History additionally waits on OG021-03's artifact (FR031), writes on OG021-07's digest and an action layer (FR114, P-021-09), attachments on Feature 027 (DEP021-027-01), and voice on Feature 028's own gates.

## Rollout and rollback

- Roll out additively: schema → disabled flags → shell → deterministic search → limited read-only model cohort → history → approved writes.
- Keep assistant model dispatch behind an ops breaker. Breaker-off reverts to deterministic search without removing the shell.
- Disable individual action mounts without changing domain endpoints.
- Voice has no route/config implementation in Feature 021 to roll back; it is Feature 028's (D109).
- Assistant migrations reach stage or production only after a recorded backups-first proof on the shared Postgres cluster (FR125).
- Migrations are additive; old binaries ignore new tables. Any destructive retention cleanup is policy worker behavior with receipts, never a migration rollback.

## Definition of done

All FRs map to exact-path tasks and executable checks; all required dependency versions are reciprocal; all required tests are terminal green at one exact SHA; known-bad controls turn gates red; approval gates are closed or the affected capability is objectively absent/fail-closed; 100k-corpus and browser evidence is sealed under the strict evidence schema.

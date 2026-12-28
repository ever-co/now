# Implementation Plan: Shared Action Contract and Delegated Operator Authority

**Feature**: 011
**Specification**: `specs/011-shared-action-authority/spec.md`
**Contract artifacts**: `contracts/action-contract.schema.json`, `contracts/openapi.yaml`, strict positive manifest `contracts/examples/manifest-read-valid.json`, immutable exact-byte/hash fixture `contracts/examples/canonical-vectors.json`, plus the single-pointer `.redocly.lint-ignore.yaml` exception for the executable-false 410-only legacy tombstone

## Outcome

Add one typed, in-process dispatcher that becomes the only executable path for web/browser, REST, assistant, MCP, authenticated durable internal workers, and capability-scoped admin commands. Add versioned delegated credentials, policies, approvals, reservations, continuations, audit, delivery evidence, and D64 status projections without duplicating the account, seller, financial, legal, or post-win state owned by Features 007, 009, 010, 012, and 015. D77–D79 plus D82/D87/D88/D109 are consumed as fixed decisions, not reopened policy.

**Evidence (D87, D109)**: a URL is recorded as given with its database time and never presented as verified (D87). D109 opens four upload surfaces, and the one that reaches this feature's post-slot actions is dispute evidence files. Those files are stored, scanned and size/type-limited by Feature 027 and reach Feature 011 only as server-issued upload ids, after Feature 027 is approved (GATE-027-01).

The rollout is additive and enforcement-gated. Shadow mode may compare decisions but may not execute an action twice. Once enforcement is enabled, rollback can select a compatible dispatcher build or fail affected writes closed; it can never route writes back to a direct legacy handler.

## Confirmed technical context

| Area | Current fact / constraint |
|---|---|
| Backend | Rust 1.98, edition 2024, axum, `sqlx`, Postgres; no `unwrap`, no unsafe, no stdout/stderr in libraries |
| Architecture | Tiered crates; core is pure; plugins do not import siblings; plugin effects are applied only by the host; API is the composition root |
| Current surface | Hard-coded axum handlers; SolidStart server actions call REST; assistant plugin is a stub; MCP is absent; `McpTool` capability is inert |
| Current auth | Magic-link/session implementation; `Principal` has anonymous/human/agent/staff shape but delegated API/staff authority is not threaded end to end; Feature 007 currently defines no reauthentication proof/interface |
| Money | `i64` minor units, double-entry ledger, domain + ledger + outbox in one transaction; provider calls after commit |
| Persistence | Real Postgres tests; additive immutable migrations registered manually; `FOR UPDATE SKIP LOCKED` jobs; D24 deterministic scale corpus |
| API/docs | Resource-oriented REST; target OpenAPI via utoipa; current errors are not a stable shared problem contract |
| Frontend | SolidJS/SolidStart; runtime package/client scaffolds mostly empty; human confirmation must use standard UI |

## Constitution and architecture checks

| Check | Plan response |
|---|---|
| Core purity | Put serializable action vocabulary/IDs in `crates/core`; put async/DB orchestration in a higher-tier `crates/actions` runtime crate. Do not add axum/sqlx/tokio to core. |
| No plugin sibling imports | Plugins register action definitions through `plugin-api`; dispatcher invokes through host-owned erased handlers. No plugin calls another plugin. |
| One transaction | Dispatcher owns the transaction and passes a restricted action context; plugin/domain effects, ledger commands, outbox facts, audit, reservation, and idempotency complete together. |
| Provider after commit | Payment/notification calls are authenticated worker continuations, never handler calls. Callback processing is a registered `internal_only` action forbidden on every external surface. |
| One service | Dispatcher is in process in the existing API/worker binaries. MCP is an adapter on the same process, not a new service. |
| No invented product decisions | Numeric caps, periods, expiry, rotation grace, retry/lease/backoff values, staff grants, D78 suspension threshold, legal wording, reauthentication transport/proof, and performance budgets remain explicit gates. D77 Connect-Express-only, D78 free-counted-evidence, and D79 2h/24h are fixed. |
| Absence controls | Every forbidden-path test has a deliberate mutation/control proving it can fail. |
| Real persistence | Integration, concurrency, migration, and scale verification use real Postgres, never SQLite/in-memory substitutes. |

## Proposed component placement

```text
crates/core/src/action.rs
    Stable action IDs/versions, surface/side-effect enums, redacted authority references,
    action result/problem vocabulary; no runtime or database types.

crates/plugin-api/src/action.rs
    Typed plugin action contribution and erased registration boundary.

crates/actions/
    Registry, dispatcher pipeline, authority/legal/approval/cap/idempotency guards,
    canonicalization, transaction orchestration, audit/continuation ports.

crates/auth/
    Credential hashing/resolution, API/delegated/staff credential versions,
    rotation/revocation, capability resolution, and the future Feature 007
    reauthentication proof consumer only after OWN-08 ratifies that interface.

crates/db/
    Additive migrations and repositories for registry snapshots, credentials/policies,
    approvals/reservations, action attempts, both idempotency namespace kinds, non-authoritative
    action-intent/account relations/inbox, continuations, audit/delivery evidence, and D64 projection outbox.

crates/api/
    Composition, web/REST/assistant/MCP/admin adapters, resource-route binding, problem mapping,
    generated OpenAPI and authenticated projection stream; no business/authority reimplementation.

crates/worker/
    Authenticated internal-only bindings for due continuation claiming, provider callbacks,
    notification delivery and projection publication. Post-win due/refusal/appeal handlers remain Feature 015-owned.

packages/runtime/api-client + session, apps/web, apps/admin
    Generated contracts, Feature 007-owned clean signed-out continuation handoff, operator
    authority console, human approvals, appeal review; all Feature 011 mutations bind registered actions.
```

The exact crate introduction remains subject to repository tier review. If adding `crates/actions` would violate the current tier map, the same orchestration modules may live in the host tier, but they must remain distinct from pure core vocabulary and from axum adapters.

## Dispatch pipeline design

### Transport boundary

Each of the six adapters constructs a private `DispatchEnvelope<I>` from route/tool/command/binding registration plus transport facts. The input cannot contain trusted identity or authority or a caller-selected legal snapshot. REST and web route bindings, MCP tool registration, assistant descriptors, worker bindings, and admin commands are generated or checked from one action registry snapshot. Feature 012 `browser` maps deterministically to the `web` surface.

Transport validation performs method/path/body/media/JSON/origin/CSRF checks and rejects multiple credential carriers before lookup. It then calls the same dispatcher. No adapter catches a dispatcher authorization problem and retries with a different principal or path.

### Runtime boundary

The dispatcher performs, in order:

1. contract/version resolution;
2. parse/hash exactly one credential candidate without treating it as current authority;
3. begin the caller-owned transaction and acquire the applicable global lock groups in exact order: credential/capability; policy/target; idempotency; run/continuation/approval; subject/domain including Feature 007 retired-handle generation or Feature 015 decision; Feature 012 then Feature 010 ports; sorted period/reservation; append-only evidence inserts;
4. sample DB time and revalidate credential/capability/policy/target/subject/legal/financial authority inside the transaction; allocate persistable `action_attempt` evidence for authenticated outcomes;
5. perform per-posture idempotency claim/replay/conflict and locked domain/legal/financial/Feature 015 context resolution;
6. legal challenge/receipt guard;
7. approval guard;
8. cap/reservation guard;
9. typed owning handler and effect application; post-win operations call Feature 015 `PostWinActionHandlerPort`;
10. action/audit/idempotency/continuation/notification outcome and D64 projection outbox commit.

External effects begin only after commit. All problem responses use the stable action problem shape and carry only safe details; legal failures compose the exact Feature 012 legal code/challenge contract rather than flattening it.

### Authority model

`ResolvedAuthority` contains distinct IDs for actor/principal, subject, accountable operator, legal buyer, legal seller, funding principal, credential/version, staff capabilities, scopes, and policy version. Legal and financial role resolvers are ports backed by the owning Features 009/010/012. Staff capabilities cannot satisfy buyer/seller/operator predicates.

### Idempotency and continuation

Ordinary authenticated work uses `(accountable_authority_id, action_id, contract_version, key_hash)`. Every manifest declares authenticated and signed-out postures separately, and every effectful/legal action requires idempotency. Signed-out paid acquisition remains blocked until Feature 010 adds private `F010-IDENTITY-CONTINUATION-PORT-v1`; current Feature 010 T075 is a public actor/operation status-resume surface and is forbidden. The future port exposes only `getIdentityBoundActionStatus`/`resumeIdentityBoundAction` to a Feature 007 private capability, accepts exactly authority-resolution ID/binding digest/expiry, locks and re-reads the immutable link/payment truth, derives `(identity_continuation_id, action_intent_id, action_id, contract_version, internally_derived_key_hash)`, and returns only coarse status to Feature 007. Caller/browser action/account/operation/provider/legal/idempotency inputs are forbidden. The Feature 007/010 account-birth transaction emits a durable source event; Feature 011 consumes it idempotently into one non-authoritative action-intent/account evidence relation and reconciles crash gaps without rewriting the namespace. The record stores the `ever-now-action-request-jcs-v1` canonical hash and complete frozen fingerprint. Completed replays return a redacted stored result only after in-transaction current-authority revalidation. Pending or ambiguous states return a durable continuation. `resumeActionContinuation`, action-run GET, staff polling, and action-run SSE reauthorize a current principal/capability and all private responses are `private, no-store`.

Signed-out status/resume is outside Feature 011's public transport. Feature 007 `ever-now-continuation-authority-v1` accepts only clean `GET /login/continue` status and exact empty-form same-origin/CSRF-protected `POST /login/continue` resume. Its web server opens the purpose/path-separated HttpOnly authority envelope and calls Feature 007's private `getIdentityContinuationStatus`/`resumeIdentityContinuation`. Only after Feature 007 validates token/binding/expiry and resolves the immutable continuation/action-intent mapping may future `F010-IDENTITY-CONTINUATION-PORT-v1` invoke typed Feature 011/012 ports. No Feature 011 public request accepts a raw token, request-binding grant, continuation/action-intent/provider identifier, mailbox legal-challenge response, or caller idempotency key. No signed-out identifier GET/SSE exists; unavailable results stay neutral and private/no-store.

### Caps and approval

Policies and credentials are immutable versions. The dispatcher locks/updates aggregate usage and reservations in a deterministic order. It applies the strictest credential/operator/action bound. Financial amount basis and refund replenishment are imported from Feature 010 and remain inert until OWN-02. Approval is a one-use grant bound to the complete fingerprint and consumed atomically.

### Post-slot semantics

The server resolves the purchased-time Feature 012 snapshot that freezes D79's 2h-below-8h/24h-at-or-above deadline, exact checkout disclosure, legal package, and policy version; no caller snapshot ID is trusted. Feature 011 dispatches `slot.refuse@1`, `slot.release_due@1`, `slot.appeal_refund@1`, `appeal.staff_read@1`, and `appeal.review@1` only through Feature 015's `PostWinActionHandlerPort.handlePurchasedTimeAction`, using the exact Feature 015 purchased-time-action v1 frozen input, caller transaction/lock token, no nested commit/network I/O, and a versioned decision/event/optional Feature 010 command result. Feature 015 owns D78's full-charge-including-buyer-fee refund, rolling count/risk input, evidence/appeal/review, D79 deadline, and post-win state. Under D87 and D109, appeal creation carries no evidence, and post-create `appeal.evidence_submit@1` accepts bounded free text, links and (once Feature 027 is approved) server-issued Feature 027 upload ids by value for the legal seller's evidence, each labelled `unverified` like a link (D109 binding constraint 8), preserving URL-as-given/database time. Multipart and binary bodies, data and file URLs, embedded base64, client storage locators and any Ever Now fetch of linked content are rejected; the action itself stores, scans and limits nothing (that is Feature 027's), there is no content scanning, and no upload sub-processor is chosen. D82 gives `appeal.staff_read@1` only `staff.seller_evidence.review` and `appeal.review@1` unconditional `staff.escrow_appeal.rule`; the manifest exact conditional `feature015_decision_context_includes_seller_evidence -> staff.seller_evidence.review` makes evidence consumption require both without an out-of-band authority rule, and neither implies refund authority. Feature 010 owns refund/release and D77 rail truth. Body buyer identity, Feature 007 login/continuation authority, payment/action continuation, private caller, and agent/operator assertion are insufficient. The D78 suspension threshold remains unset, interim URL/text retention is dispute-lifetime/no separate purge, evidence files are purged by Feature 027 180 days after resolution (D109 item 6; what "resolution" means is open, GATE-027-03), and appeal never moves money. Feature 007's current candidate v2 has the target refusal wire contract, but DEP-007-02 blocks its atomic generation until legacy operation ID `resolveSlotLegacyDisabled` matches Features 011/012 `legacyResolvePurchasedTimeDisabled`; v1 preserve-200 stays drift evidence. Appeal decision activation also waits for DEP-012-01 because current Feature 012 says `remedy_review_required` rather than reciprocal `risk_review_required`. All post-win activation waits for DEP-015-01 because Feature 015's current schema is not the reciprocal callable/result contract, and evidence carrying raw uploads or client locators is incompatible (text, links and Feature 027 upload ids by value are compatible). Legacy `/v1/slots/{id}/resolve` remains a no-handler 410 zero-write tombstone.

Buyer evidence files have no Feature 011 action until a buyer evidence step or a no-show claim flow is ruled (GATE-027-04). A buyer's in-window refusal refunds at once with no staff, and no upload is ever a condition of that refund (D109 item 4, D76). D78's weighing, D82's separate evidence-review scope and D76's rule that an appeal moves no money all apply (D109 binding constraint 8).

D88 adds one shared authority binding, not a Feature 011 identity state machine. `identity.handle.release_retired@1` is admin-only and resolves exact `staff.handle_retired.release`, action version, retired-handle ID and current generation under the global locks before dispatching Feature 007 `IdentityHandleAdminPort.releaseRetiredHandle`. Audit persists the actor account, capability grant ID/scope, target digest, prior/result generation, result/problem, correlation and database time. It is distinct from account suspension/moderation/refund/scope management, never automatic, accepts no recipient, and cannot register or dispatch `identity.handle.release_reserved`; reissue inherits no old state. Feature 007 owns public reason-free 410/sitemap omission and the handle compare-and-set. DEP-007-03/OWN-08 blocks release activation until the reciprocal target/handler and approved reauthentication proof exist.

### Money status and D64 projection

Authenticated action status exposes Feature 010's exact orthogonal API fields `provider_outcome` and `application_state`; neither is derived from or collapsed into the other. The repository maps the internal Feature 010 `provider_outcome_state` column to `provider_outcome` explicitly and drift-tests that mapping. Each committed visible transition appends a projection event in the same transaction with monotonic per-run source sequence and database `as_of` time. The authenticated SSE projection reauthorizes connection/resume, resumes/dedupes by event ID and source sequence, and falls back to authenticated authoritative action-status polling if its cursor is unavailable. Signed-out mailbox holders receive only Feature 007's coarse status view through the clean route, never an action-run identifier or SSE cursor. The projection contract contains no mutation operation; every state change still dispatches a registered action.

## Data and migration strategy

1. Add enums/tables/indexes/constraints without dropping or renaming existing data.
2. Register immutable migrations and prove empty/current/previous/partially applied paths.
3. Seed registry contracts from code and compare a deterministic registry digest at startup.
4. Backfill existing route/action attribution and one explicit legacy `as_of` projection in resumable batches; do not synthesize legal parties, credential versions, provider outcomes, or application states where evidence is absent—mark a typed legacy provenance instead.
5. Run `observe` mode: new dispatcher computes authorization/outcome metadata but legacy mutation executes once. Any mode capable of external effect must not execute both paths.
6. Run `enforce-read` then `enforce-non-money`, then separately gated money/authority/staff actions after imported features and product/counsel gates are ready.
7. Keep legacy handler code gated for rollback compatibility, but remove its ability to execute state changes without a dispatcher-issued unforgeable in-process permit.
8. Rollback disables affected writes or deploys a schema-compatible earlier dispatcher; new records and migrations stay intact.

## Verification strategy

### Unit and property tests

- Registry uniqueness/schema/surface/capability validation.
- Exact RFC 8785 `ever-now-action-request-jcs-v1`/`ever-now-action-manifest-jcs-v1` bytes, registry ordering, lower-hex SHA-256, and shared Rust/TypeScript valid/tampered golden vectors.
- Scope intersection and target-bound authorization generators.
- Cap/reservation conservation and approval single-use state machines.
- Credential version/rotation/revocation and continuation transfer properties.
- Problem precedence matrix, including multiple simultaneous failures.
- Post-slot half-open boundary and refund/release mutual-exclusion properties.

### Real-Postgres integration and concurrency

- Idempotency claims, denial-attempt persistence, global lock order/current-authority revalidation, transaction rollback, exact retry/lease-fence/off-by-one/exhaustion, unknown-outcome reconciliation, and restart recovery.
- Many keys under one operator cap; key rotate/revoke during dispatch; approval double consume.
- D79 7h59m59s/8h/12h deadline races, buyer refuse vs due release, D78 count/evidence/appeal after refund, D77 facilitated pre-I/O refusal, and provider callbacks through Feature 015/010 owner ports.
- Audit/notification/projection-outbox atomicity, delivery evidence transitions, and SSE publish/restart recovery.
- Migration from empty/previous/current/partial state with interrupted backfill resume.

### Adapter and browser conformance

- Generated matrix invokes each executable action through all six declared surfaces and compares normalized dispatcher observations.
- Negative matrix proves forbidden/prepare-only surfaces never reach a handler, including every external attempt against an `internal_only` worker action.
- Playwright covers neutral known/unknown signed-out acquisition, standard human money confirmation, credential/cap console changes, immediate buyer refusal, seller appeal, and staff capability denial.
- Signed-out continuation tests exercise only Feature 007's clean GET/empty-form POST plus private operations, prove current Feature 010 T075 cannot satisfy the reciprocal seam, and negatively probe Feature 011 continuation-id resume, action-run GET/SSE, raw token/grant, mailbox legal challenge, and caller idempotency inputs.
- Assistant tests deliberately try prompt/voice confirmation and authority widening; MCP/REST tests deliberately omit mandate or reuse mismatched idempotency keys.

### Mutation controls

Mutations must turn the relevant gate red: direct handler call, Feature 011 shadow post-win handler, adapter-added scope, caller-supplied operator/legal snapshot accepted, revoked key accepted after stale precheck, global-lock inversion, assistant money execution, staff boolean/polling bypass, internal worker exposed externally, current-T075 mailbox substitution, continuation/action-intent namespace or source-event evidence consumer removal, Feature 010 status dimensions collapsed/renamed, D77 facilitated success, D78 fee/count/threshold drift, D79 boundary drift, reservation lock removal, legal package/challenge drift, refund/release uniqueness removed, denial audit/projection outbox/private-no-store omitted, realtime mutation introduced, OpenAPI/tool drift, and an unindexed/per-relation-under-100k scale query.

### Scale and performance

Extend the deterministic D24 seed with independently asserted `>=100,000` rows in every relation and each idempotency namespace named by FR-070; no combined count is accepted. Run hot-operator and hot-seller power-law workloads, concurrent duplicates, worker claims, and period-boundary contention. Capture `EXPLAIN (ANALYZE, BUFFERS)`, lock waits, throughput, latency distributions, errors, dispatcher overhead, corpus/seed, build SHA, hardware, and configuration. Baseline is evidence only until OWN-07 supplies numeric budgets.

## Phased implementation

### Phase 0 — Close enabling contracts

- Freeze the D82/D88 capability/action vocabulary; obtain decisions only for remaining action/scope/surface entries, retry values, and unruled remedy grants. OWN-08 still blocks authority administration and retired-handle release until Feature 007 defines reauthentication proof.
- Align imported ports with Features 007/009/010/012/015; block signed-out dispatch until new private Feature 010 reciprocal port exists, block target dispute until Feature 007 route-contract v2 exists, and do not duplicate financial/legal/post-win decisions.
- Freeze schema/action examples and the stable problem catalog.

### Phase 1 — Pure contracts and red controls

- Add action vocabulary and manifest JSON Schema.
- Add registry validation and deterministic digest.
- Add architecture guard and deliberately failing fixtures before executable handlers.
- Generate/check REST/MCP/assistant/web/worker/admin metadata and internal-only external-forbidden constraints from registry entries.

### Phase 2 — Credential and authority persistence

- Add credential families/versions, policies, scopes/targets, capabilities, approvals/reservations.
- Implement hashing, issue-once display, rotation/revocation, database-time expiry, current authority resolution.
- Keep console-only authority-widening paths disabled with the typed dependency problem until OWN-08, then consume only the ratified Feature 007 proof interface; add negative surface/header-assertion tests.

### Phase 3 — Dispatcher, idempotency, audit, continuation

- Implement the ordered pipeline, stable/composed legal problems, canonical fingerprints, both idempotency namespaces, non-authoritative action-intent/account evidence, transaction context, audit, notification/projection outbox, and durable continuations.
- Make provider callbacks and workers re-enter registered internal actions.
- Prove crash/retry behavior with the fake provider and real Postgres.

### Phase 4 — Adapter migration and conformance

- Wrap existing resource handlers incrementally in observe mode.
- Add assistant, MCP, worker, and admin adapters in process; none calls public REST, and worker actions stay internal-only.
- Enforce read/non-money actions, then approved money and authority actions.
- Gate every registered pair with generated equivalence/negative conformance tests.

### Phase 5 — Imported acquisition and post-slot flows

- After DEP-010-01 lands, wire the Feature 007-described, Feature 009/010/012-owned signed-out acquisition continuation with the exact continuation/action-intent namespace, Feature 007 clean/private authority surface, new private Feature 010 resolved-mapping handoff, and durable source-event/inbox-backed non-authoritative post-settlement relation; current T075 remains a negative control.
- After DEP-007-02 aligns Feature 007's candidate v2 legacy operation ID and DEP-015-01 lands, bind exact paths/operation IDs to Feature 015 `PostWinActionHandlerPort.handlePurchasedTimeAction`, consume D77–D79, and retain `/resolve` as a 410 zero-write tombstone.
- Publish D64 projection events with authenticated resume/dedupe/fallback and prove the projection surface cannot mutate state.
- Keep abuse controls and compensating appeal remedies disabled until gates close.

### Phase 6 — Scale, security, migration, and rollback proof

- Extend seed/load harness; capture baseline and approved-budget evidence.
- Run property, mutation, browser, API/MCP, fake-provider, and security suites.
- Rehearse migration/backfill/restart/rollback; prove no legacy bypass can reappear.

## Delivery dependencies

| Dependency | Required interface, not duplicated state | Blocking point |
|---|---|---|
| Feature 007 | Canonical mailbox/session, neutral continuation, account birth/source event, exact identity-continuation/action-intent mapping, `ever-now-continuation-authority-v1`, candidate `identity-write-route-inventory-v2`, and D88 retired-handle state/public 410/sitemap; no current reauthentication or reciprocal `IdentityHandleAdminPort` | Signed-out authority stays Feature 007-private; dispute target waits for candidate-v2 legacy operation-ID alignment under DEP-007-02; retired release waits for DEP-007-03 and OWN-08; Feature 011 owns no handle writer |
| Feature 009 | Seller identity and immutable operator resolver | Seller-subject and legal-seller authority |
| Feature 010 | Funding/mandate resolver, amount-basis policy, D77 rail mode, durable payment/refund/release operations, exact provider-outcome/application states, and new private `F010-IDENTITY-CONTINUATION-PORT-v1` | Money execute/caps/status; signed-out lane blocked until new port because current T075 is forbidden |
| Feature 012 | Legal package/challenge/receipt resolver, server-resolved purchased-time snapshot, appeal record, exact dispute/appeals paths | Legal guard and post-slot eligibility |
| Feature 015 | Future reciprocal `PostWinActionHandlerPort.handlePurchasedTimeAction`, exact purchased-time-action v1 input, caller-transaction/lock-token rules, versioned typed result, D78 count/appeal, D87/D109 unverified evidence (URL/free text, plus server-issued Feature 027 upload ids by value on seller appeal evidence after Feature 027 is approved; bytes and client storage locators incompatible), D79 deadline and refusal/release state | All post-win handlers; blocked by DEP-015-01 until reciprocal D87/D109-compatible publication; Feature 011 has no shadow implementation |
| Domain plugins | Typed business precondition/handler/effects | Per-action registration and full conformance |

## Assistant action slice under D108 (proposal)

*This section records a proposal awaiting approval. It changes no requirement of this feature.*

**What is ruled.** D108 answers the assistant column of this feature's per-surface matrix (OWN-01) for the actions it lists, and only that column: the mode is `prepare_only`, because the Confirm executes on the web surface (Feature 021 FR054). The exact action ids stay this feature's to assign. The web, REST, MCP, worker and admin columns stay open. D108 leaves two risk classes unruled — the avatar change (D109 item 5) and the schedule tool — so neither can enter an action/risk digest.

**Why a slice is proposed.** The dispatcher this plan describes (`crates/actions`) is unbuilt, and Feature 021's D108 actions would otherwise wait on all of it. Feature 021 therefore proposes (its P-021-09) a thin in-process action layer in `crates/api/src/actions` that covers exactly D108's list and nothing else:

- a registry of D108's actions with an id and a risk class each (`normal` or `higher`, judged by the fields that change), with the avatar-change and schedule entries registered unmounted and outside any digest;
- `check` and `execute` functions that call the domain code the existing REST handlers already use (`profiles::save_profile`, `market::upsert_listing`, `market::set_paused`, `market::reset_floor`, `profiles::start_verify`, `relay::post` and `feedback::leave`), carrying the stored value of every unchanged field because both saves replace the whole record (D108 binding constraint 1);
- `console_only` preserved: an API key still gets `403 console_only` on the profile save and link verification (D108 binding constraint 5);
- the action ids and risk classes passed from `crates/api` into the assistant plugin by value at composition, so the plugin never holds a hand-copied allow or deny list.

**What the slice is not.** It is not this feature's dispatcher and claims none of FR-001's guarantees: no credential versions, delegated caps, approvals, continuations, projection outbox or six-surface parity. It adds no migration. When the dispatcher's registry exists, the slice's entries move into it unchanged — same ids, same risk classes — and the slice is then gated off, not deleted, on the call.

## Operational handoff and rollback

Before enabling each action class, finalize every tracked report, commit one candidate SHA, run the entire pinned suite from a clean checkout of that exact SHA without further tracked writes, and publish an immutable SHA-named artifact containing registry digest, canonical vectors, migration/backfill status, shadow mismatch report, conformance matrix, per-relation scale counts, product/counsel/dependency status, and rollback-compatible binary range. The artifact manifest records every file digest and source SHA; any later tracked change invalidates it and requires a fresh run. Audit and continuation records are data-bearing and must never be deleted during rollback. If enforcement cannot be safely maintained, affected writes become temporarily unavailable with a stable retry problem; reads and unrelated actions remain available.

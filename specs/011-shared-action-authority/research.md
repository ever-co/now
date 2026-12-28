# Research: Shared Action Contract and Delegated Operator Authority

## Method

This research reconciles rulings and current repository evidence before proposing a design. It does not treat an unbuilt research sketch as shipped behavior. Priority is:

1. rulings recorded in the decision log;
2. approved product decision records and repository constitution/`AGENTS.md`;
3. current code and executable tests;
4. imported Feature 007/009/010/012/015 packages;
5. derived docs and research proposals.

## Confirmed facts

### Product and authority

- D4 makes the human operator the legal buyer for an agent, requires scoped keys, server-side caps, optional human approval, instant notifications, and a full bid log. A mandate is needed for off-session money; key possession is not payment authority.
- D12 keeps authentication and authorization Rust-native and in house.
- D26 separates the staff origin/API and requires capability-based access. Moderator/staff status is not permission to move money.
- D41 establishes principal as a core primitive and records operator accountability for the MVP.
- One operator may run multiple agents, but each credential must remain independently attributable/revocable and aggregate policy must still hold.
- Console-only controls include credential/key management, spend/cap/approval settings, payment instruments, payout destinations, and webhook registration. They are not assistant/MCP self-service operations.

### Current implementation gap

- `crates/core/src/principal.rs` has `Anonymous`, `Human`, `Agent { account, operator }`, and `Staff`, and `accountable()` maps an agent to its operator. It does not carry credential version, scopes, targets, policy, legal parties, funding authority, or staff capability.
- `crates/auth/src/lib.rs` implements magic links/sessions and stores raw-token hashes, but there is no complete API/delegated/staff credential authority path.
- `crates/api/src/lib.rs` and route modules call domain/plugin code from hard-coded axum handlers; there is no shared action dispatcher in `AppState`.
- `crates/plugin-api/src/manifest.rs` names an `McpTool` capability, but no MCP action registry/server is implemented.
- `crates/plugins/assistant` is a scaffold. The assistant action client and safety contract are not implemented.
- TypeScript contract/SDK packages are scaffolded; generated shared action types are absent.
- Current HTTP error responses are not the stable cross-surface problem contract required here.

### Architectural constraints

- Core is a pure vocabulary tier and cannot depend on axum, sqlx, tokio, or a database driver.
- Plugins do not import siblings. They may contribute typed behavior through `plugin-api`; they do not authenticate, open transactions, apply effects, post ledger entries, or call payment providers.
- `crates/plugin-host/src/apply.rs` is the existing central effect boundary. Domain change, ledger command, and outbox facts commit in one transaction.
- Payment/provider calls occur after commit through durable work.
- The API binary is the composition root. MCP and assistant must be in-process adapters to the same dispatcher, not services or REST loopback clients.
- Tests requiring Postgres semantics run against real Postgres. Every absence/guard claim needs a deliberate failing control.
- D24 performance proof uses a deterministic power-law 100k+ corpus and records the corpus with every result.

### Imported feature ownership

- Feature 007 owns canonical mailbox identity, login/session rules, neutral anti-oracle responses, account birth, and `ever-now-continuation-authority-v1`. Signed-out status/resume uses only clean `GET /login/continue` and exact empty-form same-origin `POST /login/continue`; its web server opens the HttpOnly authority envelope and calls private status/resume operations. Feature 007 resolves the immutable continuation/action-intent mapping, but current Feature 010 does not publish the required private recipient. Its T075 is a public actor/payment-operation status-resume surface and cannot carry mailbox authority. The signed-out lane is therefore a blocking reciprocal dependency, not implemented proof. The payment-creates-the-account ruling says an existing mailbox starts no charge and an unknown mailbox becomes an account only after successful settlement. Current Feature 007 also has no reauthentication proof/interface. It now declares candidate `identity-write-route-inventory-v2-slot-refuse-v1` beside the immutable v1 preserve-200 baseline, but its atomic candidate names the legacy tombstone `resolveSlotLegacyDisabled`; Features 011/012 require `legacyResolvePurchasedTimeDisabled`. DEP-007-02 therefore blocks the whole route generation until that exact operation-ID seam matches; the v1 baseline remains evidence, not executable target truth.
- Feature 009 owns seller identity/kind, immutable seller-to-operator binding, and seller activation. Feature 011 must resolve those references, not create a parallel binding.
- Feature 010 owns `PaymentOperation`, provider truth, ledger/funding authority, mandate use, monetary continuations, refund/release effects, reconciliation, the exact financial amount basis, and orthogonal provider-outcome/application-state dimensions. Its OQ-PR-12 leaves cap accounting details approval-gated. D77 now fixes Connect Express as the sole live outward-money rail and requires the facilitated implementation to remain built but permanently refuse before provider I/O.
- Feature 012 owns legal package versions/digests, the exact legal problem/challenge/acceptance shapes, server-resolved purchased-time legal snapshots, response policy/deadline/disclosure, mutually exclusive post-slot money decision, and the current `/dispute`/`appeals` overlays. It requires legacy `/v1/slots/{id}/resolve` to remain an always-disabled 410 zero-write tombstone. Its current appeal-decision enum still says `remedy_review_required`; Feature 015/D82 use `risk_review_required` and keep compensating remedies separately gated, so DEP-012-01 blocks decision activation rather than allowing an alias.
- Feature 015 owns purchased-time finalization and post-win handlers/state. Its package consumes Feature 011 authority and owns D78 refusal counting/risk input/evidence/appeal, D79 deadline application, refusal/release transitions, and typed post-win outcomes. Its current `purchased-time-action.schema.json` defines the frozen dispatcher output but no reciprocal named callable/result interface, so Feature 011 must gate on DEP-015-01 rather than wire its own domain lifecycle.

### Rulings: post-slot action authority and D77–D79

- `end_at` is the action-eligibility boundary.
- Buyer refusal inside the post-slot response window triggers an immediate automatic refund; staff is not required.
- Buyer silence through the response deadline triggers automatic release.
- Seller contest creates a staff appeal. It does not hold or reverse the refund.
- D77 permits outward success only through Stripe Connect Express; facilitated stays built and permanently refuses before provider I/O.
- D78 makes refusal a free full-charge refund including the buyer fee and counts it in a rolling completed-purchase rate. D82 closes the staff model as named non-implying capabilities and separates seller-evidence review, escrow-appeal ruling, refund issue, account suspension, and scope management. D87 sets the evidence lane to bounded free text plus links: preserve URL-as-given and database submission time, always label unverified, and never fetch linked content. D109 adds dispute evidence files, which Feature 027 stores and scans; this feature carries only their upload ids. The suspension threshold remains unset and appeal never moves money.
- D88 makes a public retired handle a reason-free 410 omitted from sitemaps and requires a distinct, audit-logged staff-only release capability. It does not authorize reserved-name release; reissue transfers no prior account identity, history, rank, sales, feedback, verification, claim, session, or credential state. Feature 007 owns the handle state/handler, while Feature 011 owns the fixed shared action/capability/target/audit contract.
- D79 fixes the window to 2h for duration `<8h` and 24h for duration `>=8h`, including 12h, and requires exact checkout disclosure.

## Research proposals that are not confirmed decisions

The product research proposes example scope names such as `read`, `bid`, `sell`, and `payout`; per-key amount/day caps; example approval thresholds/expiry; example rate limits; and example API deprecation windows. These are useful design inputs but are not approved defaults. This package defines mechanisms and explicit gates rather than silently adopting those numbers or vocabularies.

Research documents also sketch action traits, one registry, generated adapters, RFC-style problems, API keys with safe prefixes/last-four display, and one action span across surfaces. Those designs align with product/architecture constraints but are absent from current code, so this package labels them **Proposed**.

## Decisions made by this specification

### R-01 — One in-process dispatcher, no generic remote executor

**Decision**: Introduce a typed in-process dispatcher. Resource-oriented REST routes, web/browser server actions, assistant tools, MCP tools, authenticated internal worker bindings, and capability-scoped admin commands bind to a fixed action/version. The manifest enumerates all six Feature 011 surfaces; `web` maps deterministically to Feature 012 `browser`. There is no public `POST /actions/{id}:execute` escape hatch.

**Why**: A single runtime path prevents policy drift, while a generic remote executor would expand attack surface, obscure resource semantics, and tempt clients to submit trusted metadata.

**Rejected**:

- MCP/assistant calling public REST: adds network/auth/idempotency failure modes and makes REST the accidental policy owner.
- One dispatcher per adapter: cannot prove parity and creates bypasses.
- A new authorization microservice: violates the one-app self-host path and cannot own the caller's database transaction.

### R-02 — Pure action vocabulary plus higher-tier runtime orchestration

**Decision**: Keep stable IDs/enums/redacted contract types in pure core. Put async database orchestration in a new higher-tier action runtime crate or equivalently tiered host module.

**Why**: The action concept is core vocabulary, but transaction/worker/runtime dependencies would violate core purity.

### R-03 — Roles stay separate

**Decision**: Persist and thread actor/principal, subject, accountable operator, legal buyer, legal seller, funding principal, credential/version, surface, and staff capability separately.

**Why**: Collapsing any pair produces real authority errors: an agent is not the legal buyer, a seller profile is not necessarily the human operator, and staff review is not financial authority.

**Rejected**: `effective_user_id`, `on_behalf_of`, or one `principal_id` column with context-dependent meaning.

### R-04 — Immutable credentials and policies

**Decision**: Credentials belong to a family but every issued secret is an immutable version. Policy, scope, target, cap, and capability changes create new versions. Raw secrets are shown once and stored only as hashes plus safe display metadata.

**Why**: Historical attribution and idempotency must not change when a key rotates or a policy changes.

**Safe default**: No old/new overlap for new work until rotation grace is decided.

### R-05 — Strictest-bound authority intersection

**Decision**: An action is allowed only by the intersection of action manifest, credential, operator policy, subject/target binding, legal authority, and Feature 010 financial mandate. Staff capability is an additional explicit predicate, never a shortcut.

**Why**: A credential must not widen its issuer; an adapter must not widen a manifest; mandate alone must not bypass cap/scope.

### R-06 — Reservations serialize in Postgres

**Decision**: Cap checks and reservations are durable, version-bound, amount/currency-specific state transitions taken under deterministic locks. Aggregate operator caps span multiple keys when policy declares them operator-wide.

**Why**: Read-then-write counters or per-process caches overspend under concurrency. Postgres is already the transactional authority.

**Gate**: Exact amount basis, period shape, replenishment, and provisional behavior wait for Feature 010/decisions.

### R-07 — Approval is a frozen one-use grant

**Decision**: Approval binds the complete action fingerprint, authority roles, legal package/receipt, policy, amount/currency, expiry, and use count. Default mechanism is single use; a changed field invalidates it.

**Why**: Approval of “a bid” cannot become approval of a larger bid, another seller, new terms, or another action version.

### R-08 — Authenticate/authorize before safe replay

**Decision**: Exact completed idempotency replays return stored results without re-executing business/legal/cap/effects, but only after in-transaction current authority revalidation for the same accountable action/subject. Every effectful/legal manifest declares posture-specific required idempotency. Signed-out acquisition stays blocked until Feature 010 adds private `F010-IDENTITY-CONTINUATION-PORT-v1`; current T075 is forbidden. That future port has only `getIdentityBoundActionStatus`/`resumeIdentityBoundAction`, a Feature 007 private-capability caller, exact authority-resolution ID/binding digest/expiry input, locked immutable-link/payment re-read, internally derived downstream tuple/key, and coarse status output. Caller/browser action/account/operation/provider/legal/idempotency inputs are forbidden. Account birth emits a durable source event consumed idempotently into Feature 011's non-authoritative evidence relation, closing the after-commit crash gap without changing the namespace. A rotated key can resume only by proving current authority; revocation does not resurrect it. Public/browser raw token, request-binding grant, continuation/action/provider id, caller idempotency key, mailbox legal-challenge response, identifier-only GET/SSE, and agent/operator substitution remain forbidden.

**Why**: Revalidating changing business state would make retries non-idempotent; returning stored results before current authorization would leak data after revocation.

### R-09 — Ordered stable problem precedence

**Decision**: Transport/credential ambiguity precedes lookup. The dispatcher then starts a transaction, follows one global lock order, and revalidates credential/capability/policy/target state before it persists authenticated denial evidence or returns a replay. Idempotency conflict/replay precedes mutable legal/cap/business evaluation only after that current-authority check; legal precedes approval; approval precedes cap reservation; handler/dependency outcomes come last.

**Why**: The same multi-failure request must yield the same safe result on every adapter and must not leak deeper facts to an unauthorized caller.

### R-10 — Assistant is prepare-only for money and authority widening

**Decision**: The assistant invokes the same action/version but its manifest mode stops at a standard durable human continuation for money execution and authority-widening actions. Chat/voice cannot confirm them.

**Why**: This implements the ruled human confirmation boundary without a second assistant policy engine.

### R-11 — Audit and projection intent are in the transaction; delivery is after commit

**Decision**: Every authenticated attempt first has a structurally persistable append-only attempt/audit pair even when no action run exists. Action/audit/idempotency/reservation/continuation, notification intent, and D64 status-projection event otherwise commit with the domain/ledger outcome. Notification delivery and projection publication are outbox-driven with versioned leases/retry counts. Projection events carry monotonic source sequence and database `as_of`, reauthorize and dedupe on resume, provide capability-equivalent staff polling/SSE, fall back to authoritative status polling, and never encode mutation commands. Every private success/error is `private, no-store`.

**Why**: Queueing is not delivery, and an action without its required audit/intent is an incomplete money action. External delivery cannot be part of the database transaction; a separate realtime writer or mutation channel would fork truth from the dispatcher.

### R-12 — Post-slot state is automatic, appeal-only staff involvement

**Decision**: Feature 011 binds fixed post-win actions to Feature 015's future reciprocal `PostWinActionHandlerPort.handlePurchasedTimeAction`; it does not own a lifecycle. The input is exact purchased-time-action v1, the in-process call uses the caller transaction plus opaque lock token and no nested commit/network I/O, and the versioned result contains only decision/event/optional Feature 010 command references. DEP-015-01 blocks activation until Feature 015 publishes that callable/result contract, replaces its stale typed-upload evidence semantics with D87/D109 evidence (bounded free text/link assertions, URL-as-given, database submission time, and `unverified`, plus server-issued Feature 027 upload ids on seller appeal evidence once Feature 027 is approved, with no byte, client-storage-locator, fetch or scanning authority), and replaces its current generic staff-authentication gate with D82's exact evidence-read/unconditional-rule/conditional-evidence grants. Feature 012 freezes D79's 2h-below-8h/24h-at-or-above deadline/disclosure. Feature 015 applies it and records D78's free full-charge-including-fee refund/count/appeal. D82 separately gates `appeal.staff_read@1` with `staff.seller_evidence.review` and `appeal.review@1` with unconditional `staff.escrow_appeal.rule`; its manifest declares `feature015_decision_context_includes_seller_evidence -> staff.seller_evidence.review`, so evidence-consuming decisions require both through the same registry and current-grant revalidation rather than an out-of-band check. Neither implies refund authority. D77 fixes Connect-Express-only outward success and permanent facilitated refusal. The D78 suspension threshold remains unset and appeal never moves money. Feature 007's candidate v2 dispute request/202/result is present, but its atomic legacy member still uses incompatible `resolveSlotLegacyDisabled`; DEP-007-02 requires the F011/F012 `legacyResolvePurchasedTimeDisabled` name before activation. Legacy `/resolve` remains a 410 zero-write tombstone throughout.

### R-12a — D88 retired-handle release is an authority action, not an identity transfer

**Decision**: Register exactly `identity.handle.release_retired@1` as a Feature 007-owned `IdentityHandleAdminPort.releaseRetiredHandle` staff-write reachable only on admin with exact `staff.handle_retired.release`, action-version plus retired-handle ID/generation target, required idempotency, current capability/target revalidation, and append-only accepted/denied/replay audit containing actor account, grant ID, canonical scope, target digest, prior/result generation, correlation, and database time. It is distinct from and implied by none of `staff.account.suspend`, moderation, refund, or scope management. Public 410/sitemap behavior is non-executable. Automatic/bulk release and `identity.handle.release_reserved` are forbidden. Release only makes a name eligible for later ordinary allocation and never carries old identity/history/rank/sales/feedback state. DEP-007-03 and OWN-08 block activation until Feature 007 publishes the reciprocal target/handler and reauthentication contract; Feature 011 creates no shadow handle writer or invented proof.

**Alternatives rejected**:

- Reuse account-suspension authority: silently grants namespace reassignment power to enforcement moderators.
- Treat release as a public/worker operation or accept recipient identity: violates staff-only deliberate release and turns a name release into identity transfer.
- Reuse the machinery for reserved names: D88 explicitly leaves D84 reserved release unauthorized.
- Audit only a generic success: cannot prove which capability and retired generation authorized the reassignment.

**Why**: This is the exact 09:26 ruling and avoids turning staff into buyer/seller/funding authority.

### R-13 — Additive enforcement rollout, fail-closed rollback

**Decision**: Observe/shadow decisions, then enforce by action class. Legacy direct handlers remain code-gated during transition but require a dispatcher permit to mutate. Rollback never reenables unauthenticated/direct writes.

**Why**: Dual execution would duplicate effects; restoring an old bypass is not a safe rollback.

### R-14 — Reauthentication is an explicit blocked interface gate

**Decision**: Authority issue, rotation, revocation, policy replacement, and approval administration require a ratified Feature 007 reauthentication proof interface. Because no such current interface exists, Feature 011 exposes a typed dependency-unavailable result and leaves these actions disabled until OWN-08. It does not invent `X-Ever-Now-Reauthentication`, a body claim, a timeout, or a proof format.

**Why**: Treating an unimplemented carrier as confirmed authentication creates a security bypass and an undocumented cross-feature dependency.

### R-15 — Legal errors compose Feature 012 exactly

**Decision**: Feature 011 locally composes the exact Feature 012 legal code enum and compatible `LegalChallenge`/`LegalAcceptanceSubmission` structures, with drift comparison against the overlay. It does not `$ref` into an OpenAPI Overlay update subtree and does not flatten legal challenges into a generic closed problem.

**Why**: Every adapter must retain the legal recovery contract while Feature 012 remains the owner and independently executable tooling must still validate Feature 011's OpenAPI root.

### R-16 — Exact global locks and denial evidence

**Decision**: Acquire credential/capability, policy/target, idempotency, run/continuation/approval, domain/Feature 015, Feature 012 then Feature 010, sorted period/reservation, and append-only evidence groups in that order. Sample DB time and revalidate current authority inside the transaction. Persist authenticated denials through `action_attempt` plus nullable-run audit; if evidence cannot commit, no domain effect commits.

**Why**: Pre-transaction credential checks race revocation, inconsistent port lock order deadlocks, and a mandatory audit row cannot reference an action run that never existed.

### R-17 — Retry is a versioned approval-gated state machine

**Decision**: `attempt_count` counts externally started calls. Increment and fence before I/O only when below `max_attempts`; after attempt `A`, index backoff `A-1` only if `A < max_attempts`; the max attempt terminates without indexing. Lease recovery reuses the same effect identity and provider-unknown goes to reconciliation, never blind reinvocation. OWN-09 must approve exact values before enablement.

**Why**: An informal “bounded retry” still permits off-by-one calls, duplicate delivery after ambiguity, and unreviewed operational policy.

### R-18 — Exact canonical bytes and exact-SHA proof

**Decision**: Use RFC 8785 JCS profiles `ever-now-action-request-jcs-v1` and `ever-now-action-manifest-jcs-v1`, exact lower-hex SHA-256, deterministic registry-array ordering, and shared immutable Rust/TypeScript vectors. Final tracked reports precede the candidate commit; validation runs fresh on one clean exact SHA and publishes an immutable SHA-named artifact. Any later tracked byte invalidates the result.

**Why**: “Canonical JSON” without a byte profile is not interoperable, and a green run from pre-report bytes is false release evidence.

## Exact problem precedence research outcome

| Order | Check | Stable outcome class | Information rule |
|---:|---|---|---|
| 1 | Transport/body/origin/CSRF/credential-carrier ambiguity | transport problem | No credential lookup or domain query |
| 2 | Registered action/version resolution | contract problem or concealed not-found | Staff/private registry details concealed |
| 3 | Credential candidate parse/hash, then transaction/credential lock/current state revalidation | authentication problem | Invalid presented key never becomes anonymous; revocation linearizes here |
| 4 | Locked surface/principal/credential/staff/scope/operator/subject/target authorization plus authenticated attempt/audit persistence | authorization, typed dependency-unavailable, concealed not-found, or evidence failure | No cap/legal/business detail; denial remains persistable without action run |
| 5 | Posture-specific idempotency key syntax/claim, mismatch, exact replay, pending/ambiguous continuation | conflict/replay/continuation | Exact replay follows current authority and does not re-run mutable guards |
| 6 | Locked subject/domain/legal/financial context and eligibility | concealed not-found or precondition | Database time; deterministic lock order |
| 7 | Legal package/challenge/receipt | legal challenge/problem | No approval/reservation yet |
| 8 | Fingerprint-bound human approval | approval continuation/problem | Assistant stops here for money/authority |
| 9 | Cap and reservation | cap/reservation problem | Strictest versioned bounds, one currency |
| 10 | Handler/effect/dependency | result, durable pending, or dependency problem | External ambiguity becomes continuation |

Problem details never contain raw credentials, canonical mailbox existence, hidden resource existence, full provider response, cap headroom for an unauthorized caller, or internal staff capability inventory.

## Contract choices

- OpenAPI 3.1 is the root REST artifact and uses `application/problem+json` aligned with RFC 9457.
- `action-contract.schema.json` is the registry artifact for action IDs/versions, surface mode, side effect, schemas, exact handler-owner port, per-posture idempotency, legal/audit/notification/retry metadata, required projection declaration, schema-enforced `manifest_action_key` self-binding (compiled from the root ActionKey with no duplicated driftable values), and canonicalization profile.
- Resource operations use `x-ever-now-action-id`, `x-ever-now-action-version`, and `x-ever-now-surface-mode` to prove linkage; the action catalog and D64 status stream are read-only discovery/projection, not execution.
- MCP, assistant, worker, admin, and web/browser descriptors are derived/checksummed from the same manifest. Server-derived identity/authority/legal-snapshot fields do not appear as writable input schemas.
- Legal problem/challenge/acceptance structures are executable local composition checked for drift against Feature 012; dispute and appeal path/operation identifiers match its current overlay.
- Idempotency keys and bearer continuations have schema bounds but no unapproved retention/default-expiry or retry/lease/backoff value; OWN-09 keeps external retries disabled.

## Testing implications

- Conformance is generated from manifests, so a newly registered pair across all six surfaces cannot land without a test; internal-only actions have explicit external-forbidden controls.
- Property testing targets authorization intersection, canonical fingerprints, reservation conservation, state-machine legality, and post-slot mutual exclusion.
- Mutation tests are required because “no bypass,” “never executes,” “never overspends,” and “never leaks” are absence claims.
- Browser tests are necessary for assistant-to-human handoff, neutral signed-out acquisition, console-only authority changes, and seller/staff appeal UX.
- Real-Postgres concurrency is necessary for both idempotency namespaces, source-event/inbox evidence adoption, denial auditing, global lock order/revocation linearization, reservations, approvals, worker leases/off-by-one exhaustion, refund/release uniqueness, projection outbox/restart, and additive migrations.
- Scale evidence extends the D24 corpus with independently counted `>=100,000` rows in every FR-070 relation; numeric performance budgets wait for approval.

## Unresolved rulings and counsel decisions

See the `Explicit gates` table in `spec.md`. The implementation may create typed enums and disabled configuration for these gates, but must not select default values or enable behavior by inference.

## Sources inspected

- the roadmap
- the decision log and individual decision records, especially D4, D8, D12, D13, D14, D21, D24, D26, D35, D41, D54, D62, D65, D77, D78, D79
- the product research on the agent surface and MCP, API design and OpenAPI, the assistant
  architecture and the plugin architecture
- `docs/product/**`, `docs/architecture/**`, current `crates/**`, `apps/**`, and `packages/**` surfaces
- Feature 007 current package `.specify/specs/007-identity-magic-link/**`
- Feature 009 draft package `specs/009-seller-activation/**`
- Feature 010 draft package `specs/010-durable-payment-rail/**`
- Feature 012 current package `specs/012-legal-publication-consent/**`
- Feature 015 current package `specs/015-purchased-time-fulfilment-recovery-reputation/**`

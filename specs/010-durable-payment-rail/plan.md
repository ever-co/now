# Implementation Plan: Durable payment-rail execution and reconciliation

**Spec**: `spec.md`

**Input**: Approved `spec.md`, its product/accounting clarifications, Draft 008 evidence contract,
existing rail-neutral payment contract, and the exact landed BUILD base selected at implementation
time.

## Summary

Introduce one immutable durable operation before every provider call, execute/inspect outside
database transactions with one derived provider key, and apply verified results atomically to the
domain, position-aware ledger, audit and outbox. Add signed raw-notification ingestion, operation/
event/balance reconciliation, classified retry/break handling, hosted-action status and incremental
adapters for every money domain. Include capture-level refund/dispute budgeting, alternative refund,
all slot shapes, obligation-aware provider drain, delivered D4 notice/bid-log proof and least-
privilege one-database enforcement. Preserve existing routes/contracts/migrations and never infer
external success from legacy ledger history.

## Technical Context

**Language/Version**: Rust workspace pinned by `rust-toolchain.toml`; TypeScript/SolidJS SSR surfaces.

**Primary dependencies**: Axum API, SQLx/PostgreSQL, Tokio worker, current exact-pinned
`async-stripe` adapter, serde, time, tracing, Playwright, Vitest.

**Storage**: PostgreSQL, using new additive core/payment-plugin migrations under one ordered runner.

**Testing**: Rust unit/property/contract tests; real-PostgreSQL integration; raw HTTP webhook tests;
Playwright release-artifact journeys; fake-rail failure matrix; protected Stripe test-mode lane.

**Target**: API + worker + web and self-host/deployment artifacts. No client handles card/bank data.

**Performance goals**: Operation creation remains one bounded domain transaction; payment jobs drain
with no unbounded backlog; reconciliation cursor lag and oldest pending age remain within approved
operational limits. Initial runs characterize limits; unruled numbers are not invented.

**Constraints**:

- no provider network call in a DB transaction;
- exact provider key/immutable rail+entity on every retry;
- provider-neutral core vocabulary and no provider status branching outside adapters;
- no removal of existing routes, enum variants, jobs, migrations or docs;
- no secret, action URL, raw card/bank/identity data or full provider payload in logs/evidence;
- live money disabled until approval/accounting/provider-approval gates are resolved;
- `DATABASE_URL` and `LEDGER_DATABASE_URL` must canonicalize equal for one launch transaction;
- BUILD's in-flight money paths are not implementation input until a clean reviewed SHA exists.

## Constitution Check

| Gate | Plan response |
|---|---|
| Specification before code | This Draft, product/accounting checklist and analysis must pass before implementation. |
| Plugin-first/provider-neutral | Contract lives in payments API; fake and Stripe provide `payments`; provider route/jobs/schedules/migrations register through declared plugin capabilities and drain historical obligations before full withdrawal. |
| Core alone moves money | Verified result application is the only ledger writer; domain plugins propose typed continuations. |
| One action, every surface | Rank/time/status actions are one closed application service adapted by UI, REST, assistant and MCP; provider/staff/operator-console exceptions are explicit. |
| Real-time every page | Safe operation transitions emit one outbox fact into the existing live page lane; no provider/action secret enters SSE/WS. |
| Self-host baseline | Plain app + PostgreSQL boots with money disabled; explicit demo proves simulated operations; live mode is opt-in/fail-closed and adds no mandatory service. |
| Transactional effects | Operation creation commits with domain pending state/job; result commits with domain/ledger/audit/outbox. |
| Money/trust verification | Real Postgres, 32-way races, crash boundaries, real provider, browser and reconciliation known-dirty controls. |
| Performance at real scale | Queue/reconciliation/backlog/fan-out measured under canonical workload via Draft 008. |
| Additive/no removal | New tables/types/adapters; old routes/contracts remain for a ruled compatibility interval. |
| Same artifacts | Release E2E/provider/reconciliation consume the immutable build artifact, not stale local outputs. |

Pre-implementation blockers: complete unresolved OQ-PR-01..09 and OQ-PR-11..15 as applicable
(OQ-PR-10 is resolved by D25/D35); run Spec Kit clarification/analyse, Redocly and executable
trace coverage; resolve every finding; then obtain approval/freeze; pin the exact clean source
base; ensure no overlapping BUILD claim. Any normative edit after approval reopens analysis+approval.

## Architecture

### 1. Creation and immediate-attempt seam

```text
authenticated domain command
    └─ transaction A
       ├─ validate/lock quote or aggregate
       ├─ allocate server effect type/subject/generation + enforce uniqueness
       ├─ reserve pending domain continuation
       ├─ insert immutable payment_operation
       └─ enqueue operation.execute
commit A
    └─ API may acquire lease and call executor for low latency
       (worker may do the same after crash; one CAS lease/state)
```

The API response is an operation representation: terminal result, provider pending or principal-
scoped action required. Actor agent and accountable/legal/funding operator are distinct: both may
read the safe status under their authority, but only the operator receives a hosted action URL.
It never synthesizes success from a browser query.

### 2. Executor and result application

```text
lease operation → build exact rail-neutral request → call PaymentRail outside tx
    ├─ retryable/ambiguous → append attempt + schedule exact-key retry
    ├─ action/pending      → append attempt + monotonic state
    ├─ declined/permanent → append attempt + terminal domain failure tx
    └─ verified result    → transaction B
                           ├─ re-lock operation/domain
                           ├─ compare immutable provider fields
                           ├─ preserve provider outcome + external ledger fact
                           ├─ if admissible: apply domain continuation
                           ├─ else: domain-unapplied + break + compensation intent
                           ├─ audit/outbox
                           └─ advance execution/provider/application states independently
```

The result-application service is shared by direct executor responses, verified webhook object
inspection and pull reconciliation. Provider success after a stale quote/race is never relabelled
failure: the external capture/obligation remains true while the domain application and compensation
state explain what is still pending.

### 3. Contract evolution

Add versioned provider-neutral concepts rather than provider statuses:

- `RailOutcome<T>`: succeeded, action required, provider pending;
- `AuthorizationWindow`: provider-authoritative `capture_before`, observed-at and exact hold binding;
- `SlotCommitment`: concrete start/end, purchasable duration, D36 configured lead and working-
  availability version frozen before money; it is not an authorization-window surrogate;
- `CustomerAction`: hosted/SDK continuation with safe expiry and opaque transient data;
- `PayeeStanding`: can receive, needs action, restricted;
- non-money instrument-setup/payee-onboarding operation requests and verified bindings;
- `InspectRequest/InspectedObject`: authoritative current state;
- `EventCursor/Page` and `RailBalanceSnapshot` by opaque position;
- ambiguous/mismatch error classes, exact-create recovery capability/horizon and explicit guidance.

Compatibility implementations wrap current authorize/capture/release/refund/transfer/payout
methods. A compile/AST guard plus known-dirty fixture enforces provider-neutral vocabulary.
Capture resolves the bound authorization and checks database time; an absent, near or crossed
deadline triggers authoritative inspection. Admission also proves the deadline covers scheduled
close plus a versioned guard. Independently, seller/listing validation enforces D36 configured lead
no greater than the purchasable duration and all adapters disclose the frozen concrete start/end.
Expired/canceled/released truth issues no capture call.

### 4. Position-aware ledger

Introduce platform, connected-provider, seller-claim, refund, fee, reserve, adjustment, receivable
and loss positions from `data-model.md`. Provider request intent and provider-confirmed fact are
separate types. OQ-PR-05 first determines whether connected seller balance is an Ever Now asset or
seller-owned off-balance position and at which event the seller payable discharges; payout cannot
discharge it again. OQ-PR-13 fixes post-settlement refund/clawback allocation. Existing generic
`rail:funds` history remains readable and receives a legacy classification instead of a rewrite.

Add one locked capture-level budget with reversible reserved/provisional/settled/released/reversed
allocations shared by card refunds, disputes, chargebacks and alternative refunds. Pending customer
status and provider available/pending/outbound/reserved balance transactions remain separate facts;
each provider fact posts once at its observed transition under non-posting `rail:platform`. Terminal
card-refund failure atomically hands its reservation to the selected-provider hosted-beneficiary
bank-push operation while keeping buyer debt and seller/fee reversals. Provider principal and fee
observations are separate; double principal debit remains two facts plus a receivable/loss break,
never a second buyer reimbursement. Ordinary provider costs are Ever Now expense; only elected Instant
Payout posts the ruled 1.5% seller fee, and commissions round upward.

Accounting approval is a hard gate before these entries become authoritative. Unit tests alone do
not substitute for the approval or provider balance reconciliation.

### 5. Notification and reconciliation

The provider plugin registers a raw-body endpoint per entity through the plugin host. Signature
verification happens before parsing. Before acknowledgement it writes keyed event/payload digests,
secret-config version, minimum protected retrievable event/object locator and inspection job. A
same-event/different-digest or orphan object opens a break. Optional raw-body retention is separate.
The HTTP `NotificationAcknowledgement` (`accepted|duplicate`) is type-distinct from persisted receipt
processing lifecycle. The canonical route parameter is `{platform_entity}`.

Three independently schedulable loops share a reconciler service:

- stale operation/object inspection;
- event stream scan with durable cursor + overlap/dedupe;
- balance snapshot comparison by rail/entity/currency/position.

Mismatches create immutable breaks. Finance actions create new exact operations; there is no
force-success path.

### 6. Domain integration order

Migrate one path at a time so each has an independently useful vertical slice:

1. rank direct charge (no seller transfer; safest provider rehearsal);
2. provider-hosted instrument setup + operator mandate/cap reservation for agent-funded rank/time;
3. hold-lane authorize/release/capture;
4. capture-lane direct capture/refund;
5. settle + seller eligibility/transfer/tranche;
6. payout onboarding/request/status/failure;
7. seller-activation Draft 009 consumes the completed rank/provider result/claim-token service;
8. provider observations + dispute/chargeback compensation remain linked; case policy is separate.
9. 15/30-minute fixed whole-period prepaid blocks (per-minute money blocked by OQ-PR-15); hour/day
   guarded holds; week/month one/weekly tranches; explicit
   static control that 010 adds no year scaffolding under D15/D19/D53;
10. D74 pre-start cancellation, seller refusal/no-show without runner-up and full-price rank reclaim.

No path may bypass the operation service after its slice lands. Compatibility behavior remains
gated and tested until the approved interval ends; this feature does not delete it.

### 7. API and browser boundary

The OpenAPI contract defines authorized operation status/action-resume and the Stripe plugin's raw
notification acknowledgement. Domain-specific checkout creates operations through closed application
services; it exposes no free-form “move money” API. UI, REST, assistant and MCP adapt the same rank/
time/status actions and return the same frozen D35/D50 disclosure version/source. An agent sees
`operator_action_required` without the operator's hosted URL. D4 purchases require the complete
durable bid log plus delivered operator notification evidence, not merely enqueue.

Finance routes are conditional on OQ-PR-07. Until capability approval, the same data is available
only as sanitized read-only operator reports/CLI. Middleware applies `Cache-Control: no-store` to
every private success/error, and RFC 7807 uses a closed safe allowlist.

### 8. Secret and evidence boundary

- Credentials/webhook secrets remain environment/provider secret configuration, resolved without
  printing values.
- Provider object ids are protected correlation, not public API fields.
- Action URLs/client secrets are transient owner-only data and redacted from telemetry.
- Raw webhook retention follows OQ-PR-04; keyed digests support dedupe while the minimal protected
  opaque locator independently supports later authoritative retrieval.
- Real-provider evidence stores sanitized ids/status/timing, never credentials or card details.
- Per-entity config binds provider approval/capabilities, D66 `EVER NOW` descriptor and marketplace
  disclosure; new routing can stop while historical credential/notification/reconciliation drains.

### 9. Database target and ledger ownership boundary

Resolve exactly `DATABASE_URL` and `LEDGER_DATABASE_URL`. Canonical-equal targets create one pool and
one atomic result transaction; unequal targets fail boot/money readiness before operation/provider
work until a separately specified split-write protocol exists. Additive PostgreSQL migrations create
the ledger-owned schema/role/grants. The application uses approved ledger interfaces only, with a
known-dirty direct-write/over-grant test.

## Project Structure

### Documentation (this feature)

```text
specs/010-durable-payment-rail/
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── traceability.md
├── tasks.md
├── checklists/requirements.md
└── contracts/openapi.yaml
```

### Planned source/test surfaces

```text
crates/core/src/
├── payment_operation.rs          # value types, states, canonicalization
├── money.rs / ports.rs           # requested vs confirmed vocabulary compatibility
└── error.rs

crates/contracts/payments/src/lib.rs
                                  # provider-neutral outcomes/inspect/events/balances/standing
crates/db/migrations/             # core operation/reconciliation/break schema
crates/db/src/payment_operations.rs
crates/ledger/                    # position-aware entries and reconciliation queries
crates/plugin-host/src/apply.rs   # confirmed-fact-only ledger application
crates/worker/src/payments/       # executor, handlers, reconciliation loops
crates/plugins/payments-fake/     # deterministic complete seam
crates/plugins/payments-stripe/   # calls, action, raw event verification, inspect, balances
crates/api/src/payments.rs        # owner operation status/resume + raw adapter routing
crates/api/tests/payments.rs
crates/integration-tests/tests/payment_operations.rs
apps/web/src/routes/              # private no-store operation return/status UI
apps/web/e2e/release/payment-rail.spec.ts
docs/architecture/                # corrected rail/ledger/worker truth
docs/operations/                  # reconciliation/break/runbook, no secret values
```

Provider-specific storage belongs to that plugin's migration set. Core operation/break/reconciliation
state belongs to core DB. A provider plugin never owns domain auction/rank rows.

## Delivery phases

1. **Clarification and accounting gate**: OQs, approved state/account map, provider approval boundary.
2. **Plugin/action/principal foundation**: declared payment-plugin surfaces, one action contract and
   distinct actor/accountable/legal/funding principals with versioned mandates/caps/approvals.
3. **Core schema/types**: operations, attempts, bindings, three-axis state, canonical fingerprint,
   source allocations, provider observations, constraints and migration proof.
4. **Complete fake vertical slice**: executor, states, exact retry, crash/race tests and explicit
   simulated mode with no Stripe dependency.
5. **Confirmed-fact ledger**: position accounts, shared reimbursement budget, refund/payout and
   alternative-bank-push transitions, post-settlement recovery and known-dirty accounting controls.
6. **Stripe adapter**: exact-key calls, SetupIntent/onboarding/action/pending/inspect, per-entity
   secret/config, protected locator and raw signature verification.
7. **Reconciliation/operations**: operation/event/balance loops, observations, breaks, metrics and
   read-only reports.
8. **Domain/action slices**: full-price rank reclaim → 15/30-minute blocks → guarded hour/day holds →
   week/month tranches → payout → Draft 009 consumption, with D74 cancellation/refusal/no-
   runner-up, equivalent UI/REST/assistant/MCP disclosure and operator-funded agent controls.
9. **Self-host/release proof**: money-disabled/simulated/live-invalid compositions, auth-required
   browser, real Stripe, migration/restart, load/soak, evidence bundle and fail-closed CI.

Each phase must leave tests and docs honest. No phase may call fake/ledger-only work “real payment.”

## Risk controls

| Risk | Control |
|---|---|
| Double charge after timeout | Immutable operation + same provider key/request + result CAS + 32-way/lost-response controls. |
| Provider call succeeds but domain fails | Durable continuation; provider truth retained; break + new compensation, never discard. |
| Webhook forgery/order/duplication | Raw signature verification, durable event id, provider re-read, monotonic application. |
| Missing webhook | Operation/event/balance pull reconciliation and lag alarms. |
| Poison retry | Typed outcome, capped backoff, terminal decline/permanent, explicit break. |
| Transfer/payout double discharge | Position-aware ledger and end-to-end balance/property/reconciliation controls. |
| Refund claimed paid early or provider asset posts twice | Customer state remains pending; each authoritative early/settlement balance fact posts once to posting children under non-posting `rail:platform`. |
| Refund/dispute/chargeback/alternative refund reimburse twice | One locked reversible allocation budget; principal and fee observations separate; preserve double principal debit as receivable/loss break. |
| Failed card refund recreates earnings or pays wrong beneficiary | Keep alternative-refund-due plus seller/fee reversals; selected-provider hosted beneficiary, cross-rail clearing and separately authorized linked bank-push operation. |
| Cross-rail/entity replay | Immutable binding + scoped derived key + reference mismatch refusal. |
| Secret/PII leakage | Hosted collection, opaque bindings, digest-only default, planted-secret snapshots. |
| Legacy false history | Additive unresolved/simulated classification; no inferred provider facts. |
| Unruled policy encoded in worker | Policy inputs versioned outside executor; approval gates before scheduler/live mode. |
| Agent bypasses operator authority or aggregate cap | Freeze dual principals + mandate/cap/approval versions; one atomic reservation across all operator keys; operator-only hosted action. |
| Provider success hidden by stale domain continuation | Orthogonal provider/application states; retain external fact, open one break and create only a linked authorized compensation. |
| Event replay/pre-binding loses recoverability | Keyed id digest + byte digest + protected locator; provider re-read; same-id/different-digest and orphan controls. |
| Provider plugin strands historical cases on disable | `disabled_for_new`/draining lifecycle, open-obligation proof and clean-install-only full withdrawal test. |
| Self-host accidentally runs fake/live money | Money-disabled default, explicit simulated mode, live-invalid money readiness/action failure with unrelated app readiness preserved. |
| Distinct caller keys duplicate one domain effect | Server-derived effect type/subject/generation under aggregate lock; permanent uniqueness + 32-key race and next-generation control. |
| Hold captured after provider expiry | Persist inspected `capture_before`; DB-time gate + provider re-read; fake and protected real-provider boundary/race mutations. |
| Hold admitted though it expires before close | Admission compares authoritative deadline to close + guard and releases/refuses before domain acceptance. |
| D36 lead is mistaken for hold duration | Validate configured lead against the purchasable slot, freeze working-availability-adjusted start/end before money and mutate each guard independently. |
| D74 cancellation races early seller transfer | OQ-PR-14-approved delayed eligibility or verified recovery/receivable/loss; buyer reimbursement independent. |
| MVP long slots silently unsupported | Provider-approval evidence for holding/segregation/week-month tranches or separately specified licensed rail; fake is not launch proof. Year remains explicitly out of scope under D15/D19/D53. |
| Private finance state cached/leaked | Global no-store middleware, closed RFC 7807 allowlist and planted provider/internal/PII controls. |
| Two database targets split the result | Canonical target equality, one pool/transaction, fail-before-work on mismatch and least-privilege schema/role. |

## Complexity Tracking

| Deliberate complexity | Why required | Rejected simplification |
|---|---|---|
| Dedicated operation state beyond generic jobs | Owns immutable request, provider identity, outcome and recovery. | Generic retry row cannot reconcile money safely. |
| Separate provider positions in ledger | Transfer and payout are two different external movements. | One `rail:funds` account hides/doubles movements. |
| Webhook + pull + balance loops | Any one can miss or lie by omission. | Webhook-only systems cannot prove completeness. |
| Two DB transactions around network I/O | Durability and no locks across provider calls. | One transaction cannot make external effects atomic. |
| Break/case state | Some provider outcomes need humans/compensation. | Infinite retry or force-success fabricates truth. |
| Three orthogonal operation states | Execution progress, provider fact and domain application can disagree after a crash/race. | One enum hides real provider success or falsely declares domain success. |
| Dual-principal mandate/cap state | Agent actor and accountable/funding operator are not interchangeable. | Treating the API key owner as payer bypasses D4 authority and aggregate limits. |
| Server-derived effect generation | Caller keys dedupe retries but cannot alone protect one-shot domain semantics. | Client-chosen generation or key-only uniqueness permits duplicate charges or blocks legitimate later bids. |
| Topological task phases before story closure | Crash-safe operation/schema/ledger foundations are shared prerequisites for every money story; each later story has an explicit independent closure gate and trace mapping. | Duplicating foundations inside eight story phases would create conflicting executors/migrations and false independent deployability. |

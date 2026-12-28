# Research: Durable payment-rail execution and reconciliation

**Authority order**: decisions → approved Spec Kit contracts → implementation → derived docs
→ research recommendations. A targeted idempotency correction does not discharge the broader
operation/reconciliation requirements; implementation must select and reverify its exact clean base.

## 1. Confirmed product law

| Source | Binding consequence for this feature |
|---|---|
| D1/D15/D19/D50/D53 | MVP has six presets: 15m/30m fixed whole-period prepaid blocks, hour/day guarded holds and week/month one/weekly transfer tranches. Failed card refunds require an alternative bank-push path. Stripe approval for required MVP holding/segregation/tranches is a launch gate; otherwise a licensed-holder rail is required. Later D15/D19/D53 explicitly defer year and prohibit 010 scaffolding it. D53 internally conflicts on whether per-minute monetary settlement is MVP or `[SOON]`, so OQ-PR-15 gates that claim. |
| D2 | No Ever Now-held buyer stored value. Seller wallet is a projection over connected-account/provider balances. |
| D3/D32 | Settlement/transfer/payout are distinct. Ordinary gateway/standard payout/refund costs are Ever Now expense; elective Instant Payout is seller-paid at 1.5%. Exact remaining tier thresholds/frequency/minimums stay open. |
| D23 | Money journeys require Spec Kit, docs, real PostgreSQL, deterministic ledger, idempotency, concurrency and E2E proof. |
| D30 | One provider-neutral `PaymentRail`; Stripe P1 now, future rails without core rewrite. Provider vocabulary cannot leak into the contract. |
| D55 | USD minimum sale and the separate USD rank-entry price are both ruled at $5; other-currency floors and payout frequency are configured product policy. The executor must preserve both ruled USD values while avoiding hardcoded currency assumptions. |
| D66 | Every historical money fact stores the platform entity in force. Credentials, regions and currencies are per entity; old-entity obligations remain drainable after a switch; provider objects use the `EVER NOW` statement descriptor. |
| D67 | Exact-pinned `async-stripe` RC behind the adapter only; upgrades require their own verification pass. |
| D72 | USD is launch settlement posture but currency travels with every value; fee rounding is ceiling; seller geography is provider-supported; unrecoverable chargebacks are Ever Now P&L. |
| D74 | Buyer cancellation is free only before slot start, seller refusal/no-show returns the complete charge with no runner-up, and rank reclaim charges a complete new quote rather than a delta. |

The money-path defect audit's open recommendations do not become requirements silently. D1 already requires an
alternative/bank-push refund after terminal card-refund failure; only its authority/operations details
remain open. Stripe marketplace/holding/segregation/week-month tranche approval, exact remaining payout
policy, D3↔D74 pre-start transfer recovery and any required licensed fallback remain explicit gates.

## 2. Current implementation facts

### Already useful

- `crates/contracts/payments/src/lib.rs` defines provider-neutral request/reference/error/event types
  and an object-safe `PaymentRail` implemented by fake and Stripe providers.
- `crates/plugins/payments-fake` provides deterministic decline/retry/refund outcomes and replay
  behavior; `payments-stripe` proves isolated test-mode authorize/capture/refund/release when a key
  is present.
- plugin application, outbox rows and generic jobs can commit transactionally. Generic jobs use
  `FOR UPDATE SKIP LOCKED` and reclaim an old lease.
- ledger entries already carry rail, currency and platform entity and use balanced postings.

### Missing or unsafe for external-money claims

- No worker handler calls `PaymentRail`; worker job kinds are `auction.close` and
  `escrow.release` only.
- Webhook route, raw-body verification, provider object re-read, pull event cursor, operation
  inspection and balance reconciliation do not exist.
- `PaymentRail` has no customer-action, payee-standing, inspect, event-list or balance methods.
- `plugin-host::apply` maps provider-affecting commands directly into final-looking ledger entries.
  No durable provider operation is created automatically and no provider result is required first.
- Generic jobs release every error for a fixed 60-second retry. `last_error` is not updated, no
  error class/max/backoff/break exists, and unknown/permanent work can retry forever.
- A local preflight or isolated real-Stripe contract test does not prove the application path.

## 3. Decision: one immutable operation before every call

**Chosen**: Persist a `PaymentOperation` and typed `DomainContinuation` in the domain transaction.
The provider key is derived from operation id + rail + version. The API may acquire the operation
lease after commit for a low-latency first attempt; the worker uses the identical executor for
recovery. Only one compare-and-set result application transaction may finalize the domain/ledger.
The same durability also owns provider-hosted instrument setup and payee onboarding, whose amount
is intentionally absent. It records actor agent separately from accountable/legal/funding operator,
delegation/mandate/cap/approval versions and which principal may receive a hosted action.

This creates four safe crash zones:

1. before operation commit: no provider call and no effect;
2. after operation commit/before call: worker can execute;
3. after call/before result commit: same provider key recovers the provider's original result;
4. after result commit/before HTTP response: replay returns the stored result.

**Rejected**:

- provider call inside the domain transaction: holds locks across network I/O and cannot roll the
  provider back;
- call first, record later: a crash loses ownership of a real movement;
- a new provider key on retry: can double charge after an ambiguous response;
- a generic job payload as the only record: it lacks immutable request fingerprint, provider object,
  state machine, attempts, ownership and reconciliation links.

Current official Stripe low-level error guidance confirms that network errors leave the client
uncertain, that the exact same request/key should be retried, and that a 500 is indeterminate rather
than safely failed: <https://docs.stripe.com/error-low-level>.

An idempotency key is not an infinite recovery oracle. Each adapter declares its safe exact-create
retry/retrieval horizon and inspection capability. Recovery first retrieves the known object/event;
after safe reuse can no longer be proved it opens a break rather than submitting a fresh create that
could duplicate money.

Caller idempotency is also not business-effect uniqueness. Thirty-two distinct valid keys can race
one rank claim, auction generation, refund case or payout withdrawal. The domain transaction must
allocate a server-derived `(effect type, subject, generation)` under the aggregate lock and enforce a
permanent unique guard. Equivalent callers discover the existing operation; incompatible content
conflicts. A later legitimate bid/reclaim receives a new server-issued generation, so the guard does
not become a permanent “only one action ever” constraint.

Delayed capture has an independent authoritative boundary. The rail-neutral authorization outcome
must carry the inspected provider `capture_before`; Ever Now persists it on the hold and its provider
object, uses database time and re-inspects when the deadline is absent/near/crossed. Auction close
must not infer validity from a configured card-network duration or job schedule. Stripe explicitly
documents that the Charge's `payment_method_details.card.capture_before` indicates authorization
expiry and recommends relying on that value because network rules can change:
<https://docs.stripe.com/payments/place-a-hold-on-a-payment-method> and
<https://docs.stripe.com/payments/extended-authorization>.

## 4. Decision: external facts post after provider confirmation

**Chosen**: `MoneyCommand` must be split by meaning during implementation:

- a provider request creates/links a `PaymentOperation` and any explicitly pending obligation;
- a provider-confirmed fact posts the actual hold/capture/release/refund/transfer/payout ledger
  transition and final domain continuation;
- `Settle` remains a pure internal allocation, but only after its source capture is confirmed.

The current documentation sentence “apply ledgers the command and enqueues a job” is insufficient:
for capture/transfer/payout it lets the ledger claim the external result before the provider call.
Queueing intent and recording fact must have different types/states, even if compatibility adapters
temporarily accept the old enum.

**Rejected**: keep final-looking entries and attach a provider status column later. A balanced entry
can still be economically false; reconciliation cannot tell whether it is intended or confirmed.

## 5. Decision gate: position-aware accounting without double discharge

Two provider movements are confirmed facts, but their legal accounting classification is not yet
product/accountant-approved:

1. a Connect **transfer** moves funds from the platform balance to a connected seller balance;
2. a **payout** moves that connected balance to the seller's external bank.

D3 makes transfer timing the seller trust ladder and treats payout frequency as orthogonal. The
Draft therefore must not presume that a connected seller balance remains an Ever Now asset or that a
seller payable survives until bank payout. OQ-PR-05 chooses the legal-ownership model:

| Verified fact | Seller-owned connected balance | Ever Now-controlled connected balance (only if approved) |
|---|---|---|
| Capture | Dr platform asset / Cr buyer payable. | Same. |
| Settle (internal) | Dr buyer payable / Cr seller earned + fee revenue. | Same. |
| Eligibility/tranche release | Dr seller earned / Cr seller available. | Same. |
| Transfer | Dr seller payable / Cr platform asset; connected balance is off-balance/memorandum seller status. | Dr connected-position asset / Cr platform asset; seller payable remains. |
| Payout request/settle/fail | Provider status/memorandum reservation and bank movement; no second Ever Now liability discharge. | Approved pending-liability reserve, settlement against connected asset, or restoration on failure. |

Whichever model is approved, the invariant is normative: one seller entitlement is discharged
exactly once, and connected→bank payout can never discharge again what transfer already discharged.
`rail:platform` is a non-posting reporting group; its available/pending/reserved provider children,
connected positions, fees and adjustments remain separately reconciled even where a position is
memorandum/off-balance, so the parent cannot double-count its children.

Refund accounting also depends on lifecycle position. Before settle, buyer payable can fund refund
pending. After settle, a full $105 no-show refund must reverse the $90 seller allocation and $15
Ever Now fee into refund pending. If the $90 was transferred or paid out, a verified transfer reversal,
approved seller receivable/future-earnings offset, or Ever Now loss supplies that allocation; buyer
refund truth never waits for an invented seller balance. Provider processor/refund/payout fees,
reserves, adjustments, disputes and chargebacks receive their own positions/observations.

A terminal card-refund failure does **not** undo the reason for the refund or recreate seller/Ever Now
earnings. Restore only an asset the provider proves it returned, keep an
`alternative_refund_due` liability and run D1's linked authorized bank-push fallback idempotently.
Refunds, disputes, chargebacks and the alternative refund share one capture-level budget through
reserved/provisional/settled/released/reversed allocations. A failed card refund atomically hands its
reservation to the alternative operation; a reversed dispute releases only its own principal.
Provider principal debit/reversal and fee facts are separate and post at the actual balance transition,
not again from customer settlement status. If the provider debits principal twice, preserve both
external facts and record the excess as a receivable/loss break without another buyer credit.

Stripe's current primary documentation confirms both edges: a failed refund exposes a
`failure_balance_transaction` for value returned to the Stripe balance and requires the merchant to
arrange an alternative refund; it also names `charge_for_pending_refund_disputed` and recommends
handling the dispute instead of issuing another refund to avoid duplicate reimbursement:
<https://docs.stripe.com/refunds#failed-refunds>. This supports provider-fact preservation and the
shared customer budget; it does not decide Ever Now's internal accounting authority.

Customer-facing `refund_pending` also does not prove that the provider asset is unchanged. Provider
balance transactions may move available, pending/outbound or reserved positions before terminal
status; the ledger/reconciler carries those positions separately.

This corrects two current false endpoints without pretending the unresolved ownership model is law:

1. `Transfer` and `Payout` currently both debit `seller:{payee}` and credit `rail:funds`, so a full
   provider path can discharge the same entitlement twice.
2. `RefundSettled` currently moves `refunds:pending` to `refunds:issued` but does not reduce the rail
   asset or reverse post-settlement allocation.

Stripe documents the separation between platform→connected transfers and connected→bank payouts:
<https://docs.stripe.com/connect/separate-charges-and-transfers> and
<https://docs.stripe.com/connect/manual-payouts>. It also documents that refunding a separate
platform charge does not automatically reverse related transfers. The operation graph must retain
exact source allocations and create every approved transfer reversal as a new linked operation;
it cannot infer seller recovery from buyer refund. Provider balance positions are inspected
explicitly: <https://docs.stripe.com/connect/account-balances> and
<https://docs.stripe.com/refunds>.

## 6. Decision: webhook is a durable hint, not truth

**Chosen flow**:

1. select rail+entity endpoint configuration without revealing whether an object exists;
2. read bounded raw bytes;
3. verify signature/timestamp against the exact raw bytes before JSON parsing;
4. insert keyed event-id digest + payload digest + secret-config version, allowlisted metadata and
   the minimum protected opaque event/object locator transactionally; same event id with another
   digest is a security break, not a duplicate;
5. acknowledge only after durable insert (duplicates are successful no-ops);
6. enqueue object inspection;
7. retrieve the authoritative event/object even when the notification preceded local binding,
   compare all immutable fields and bind by exact operation metadata only as a hint plus verification;
8. invoke the same result-application command used by operation polling.

Official Stripe guidance requires the unmodified raw request body for signature verification and
warns that event ordering is not guaranteed; live delivery is retried and duplicate events can be
received: <https://docs.stripe.com/webhooks> and
<https://docs.stripe.com/webhooks/signature>.

**Rejected**:

- post ledger effects from event JSON;
- acknowledge before durable receipt;
- assume delivery order;
- store/log full notification payloads by default. Provider objects can contain action secrets and
  PII; OQ-PR-04 decides encrypted raw retention. The minimal protected retrieval locator is required
  operational state and is not discarded with optional raw bytes.

## 7. Decision: three reconciliation loops

One “webhook retry” loop is not reconciliation. This feature needs:

1. **operation sweep**: stale requested/executing/action/pending/ambiguous operations; exact call or
   object inspection;
2. **event sweep**: per rail+entity cursor with an overlap window and event-id dedupe; official
   Stripe events are listable for only a bounded history, currently up to 30 days, so cursor lag is
   a launch alarm: <https://docs.stripe.com/api/events/list>;
3. **balance sweep**: provider balances versus ledger by rail/entity/currency/position, opening a
   reproducible break for every difference.

The webhook and all three loops call the same verified-result application function. A known-dirty
control must offset two positions equally so a blended-total implementation falsely passes and the
real per-position comparator catches it.

## 8. Decision: classified retries and operational breaks

`Declined`, `Retryable` and `Permanent` already exist, but durable execution also needs
`ActionRequired`, `ProviderPending`, `Succeeded` and `Ambiguous`. A server 5xx or lost response is
ambiguous even when the adapter also recommends exact-key retry.

- retryable/ambiguous: same operation/request/key, capped exponential backoff + jitter;
- declined: terminal for that attempt, safe user-facing reason code, no automatic retry;
- permanent: terminal break/compensation; no poison loop;
- action required: owner-scoped continuation with expiry;
- provider pending: inspect/webhook cadence, not repeated creation;
- exhausted uncertainty/mismatch: break + alert, never force-success.

Retry timing and attempt limits are operational configuration and must not be confused with D3
payout policy. The operation record, not generic `ever_now_job.attempts`, is authoritative.

## 9. Decision: additive compatibility, not historical invention

Existing routes, `MoneyCommand` variants, job table and provider implementations stay discoverable.
Implementation may add a versioned adapter that converts old commands to operations, then migrate
each domain producer. Nothing is removed.

Previous provider-looking ledger rows cannot be backfilled with provider ids or “succeeded” from
amount/keys alone. Migration labels them simulated/unresolved and produces a report. OQ-PR-08 must
confirm no real history exists; if it does, provider exports become the input and the migration is
a separate finance-reconciliation project.

## 10. API and privacy findings

- Owner status should expose operation id, kind, safe state, amount+currency and next action only.
  Provider ids, internal error text, raw payloads and counterparty identifiers stay private.
- All private owner/finance successes and errors use `Cache-Control: no-store`, including shared
  401/404/409/429/503 and reconciliation 200/202 responses. RFC 7807 is a closed allowlist; arbitrary
  extensions would contractually permit the exact provider/internal/PII leaks the boundary forbids.
- Provider callback paths are adapter endpoints, not core business truth. They accept raw bytes and
  signatures rather than normal JSON auth.
- Finance reports/actions require the separately approved `finance_reconcile` capability; until
  then, only sanitized read-only CLI/report artifacts are implementable.
- Card, bank and identity-document collection stays provider-hosted. No Ever Now request schema may
  accept PAN, CVC, bank account/routing or identity-document bytes.

## 11. Decision: provider integration remains a declared plugin service

**Chosen**: `payments` remains a rail-neutral service. Stripe and the deterministic fake each own
their adapter code, provider-specific migrations, raw routes, outbound-host permissions, jobs and
schedules through declared plugin capabilities. Install runs that plugin's additive migrations;
disable first enters `disabled_for_new`/drain-only mode. Historical credentials, notification,
inspection and reconciliation stay available until zero retained operations/refunds/disputes/
payouts/receipts/cursors/compensations is proved. Only a clean/no-obligation install fully withdraws
every surface; otherwise full disable is refused or requires an explicit broken/loss disposition.

Core/API code may depend on the payments contract but not Stripe object/status/id vocabulary. A
provider route is an explicit exception to the normal action surface because it verifies raw bytes;
it still feeds the same provider-inspection/result-application path. This preserves the plugin-first
constitution and makes disabled-provider and self-host modes testable.

**Rejected**: register Stripe routes/workers centrally or import its SDK/types into core. That makes
provider disable incomplete, couples the canonical schema to one rail and defeats independent
plugin migration/upgrade.

## 12. Decision: one domain action across UI, REST, assistant and MCP

**Chosen**: each rank/time/payment-status operation has one closed application action with one
authorization, idempotency, money, slot, audit, D35/D50 quality/no-warranty disclosure version/source
and error contract. UI, REST, assistant and MCP are adapters. Provider notification endpoints, staff
reconciliation CLI and operator-hosted provider UI are explicit audiences, not alternate business
implementations.

For D4 operator-funded automation, the authenticated actor agent remains distinct from accountable,
legal and funding operator. The durable operation freezes credential/delegation/mandate/cap/approval
versions. Provider-hosted SetupIntent/MIT creates the operator's instrument mandate without Ever Now
receiving card data; atomic cap reservation spans every credential for the same accountable operator.
An agent receives `operator_action_required`, never the operator's hosted action URL. Revocation,
expiry, over-cap, approval-needed or fresh SCA stops before a money call.
Every attempted D4 money action also creates a complete durable bid log and a delivered operator
notification receipt/failure. An outbox row proves intent, not delivery, so queue-only evidence is red.

D72 fee arithmetic is explicit: buyer and seller commission sides round upward in minor units;
floor and bankers rounding are mutation controls. Ordinary processing/payout/refund cost stays Ever Now
expense. Only the separately elected D3 Instant Payout produces the seller-paid 1.5% line item.

**Rejected**: surface-specific command handlers or treating the agent credential as the buyer/funder.
They produce divergent retries/fees/slots and let concurrent keys bypass one operator's limit.

## 13. Decision: slot shapes and cancellation money are explicit

The rail test matrix covers three distinct shapes, not one generic duration:

1. 15/30-minute fixed whole-period prepaid blocks capture once; a usage timer may run, but below 15
   minutes refuses before money and per-minute monetary settlement/unused remainder stays blocked by
   OQ-PR-15;
2. hour/day holds require D36's seller-configured lead to be no greater than the purchasable slot
   duration, freeze the concrete start/end after applying working availability, and are admitted only
   when authoritative `capture_before` independently covers auction close plus guard;
3. week/month capture once and transfer once/weekly, refunding undisbursed tranches on mid-period
   refusal/no-show.

Year is not the seventh MVP preset: D15/D19/D53 supersede D1's earlier year language and forbid even
schema/route/fake-provider scaffolding in this feature without explicit later approval.

D74 makes cancellation free before database-authoritative slot start and unavailable at/after start;
seller refusal/no-show refunds the complete charge with no runner-up, and rank reclaim charges the
full new quote. D3 Tier 2 may otherwise transfer at win, so OQ-PR-14 must choose delayed eligibility
or an approved reversal/receivable/loss path for cancel↔transfer/payout races. Buyer reimbursement is
never conditional on seller recovery.

## 14. Decision: one launch transaction and least-privilege ledger owner

D68 binds exactly `DATABASE_URL` and `LEDGER_DATABASE_URL`. Canonical-equal targets share one pool and
one result-application transaction. Unequal targets refuse before operation/provider work until an
approved atomic split-write protocol exists. Additive migration creates the ledger-owned PostgreSQL
schema/role/grants; direct application-role writes outside approved ledger interfaces are a required
denied control.

## 15. Decision: self-host modes are explicit and fail only the affected capability

**Chosen**: the canonical app + PostgreSQL composition boots with money disabled and keeps rank/time
and base readiness available. An explicit demo flag enables the fake rail and labels every result
`simulated`. Live mode is opt-in; incomplete provider/entity/secret configuration fails money actions
and money readiness closed without silently falling back or making unrelated app surfaces unavailable.

**Rejected**: fake-by-default, whole-app startup failure when no provider is configured, or an
unversioned live fallback. Each either risks accidental money claims or makes the documented self-host
baseline unusable.

## 16. Verification strategy

1. pure state/canonicalization/property tests with known-bad transitions;
2. fake-rail contract matrix including lost response and state inspection;
3. real-PostgreSQL operation/job/domain/ledger/outbox exact cardinality and 32-way races;
4. process-kill crash matrix at every boundary;
5. signed-notification duplicate/order/omission/mismatch tests through raw HTTP;
6. per-position reconciliation with known-dirty controls;
7. actor/operator mandate, cap, approval and 32-way cross-key reservation controls;
8. one-action UI/REST/assistant/MCP equivalence (including disclosure) plus provider-route/drain controls;
9. auth-required browser return/status journeys, zero retries;
10. protected real Stripe test-mode path through the actual worker/reconciler;
11. empty + previous-release migration/restart/rerun and plugin-owned migrations;
12. money-disabled/simulated/live-invalid self-host composition modes;
13. append-only provider-observation and provider-success/domain-inadmissible compensation proof;
14. failed-card-refund→bank-push, shared refund/dispute budget and provider balance-position controls;
15. the six MVP presets 15m/30m/hour/day/week/month, D74 cancellation/refusal/reclaim and tranche proof;
16. fee/rounding/descriptor, delivered D4 notice/full bid log and no-store/closed-error controls;
17. equal/unequal database target and least-privilege ledger-role bypass tests;
18. Draft 008 evidence bundle and fail-closed aggregate.

Fake provider evidence must say simulated. Real-provider tests that skip for missing credentials
must remain missing evidence, never success.

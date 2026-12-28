# Reviewer quickstart: Durable payment-rail execution and reconciliation

This is a Draft specification, not a claim that the money rail is wired. Run commands from the
repository root on the exact reviewed SHA. Never paste or print provider/webhook credentials.

## 1. Resolve the canonical Spec Kit feature

PowerShell:

```powershell
bash -lc 'export SPECIFY_FEATURE=010-durable-payment-rail; export SPECIFY_FEATURE_DIRECTORY=specs/010-durable-payment-rail; bash .specify/scripts/bash/check-prerequisites.sh --json --require-tasks --include-tasks'
```

Expected: `FEATURE_DIR` resolves to `specs/010-durable-payment-rail` and lists `spec.md`, `plan.md`,
`tasks.md` plus the supporting documents. Explicit selection is required because multiple feature
directories exist.

## 2. Confirm scope before implementation

Review OQ-PR-01..15. OQ-PR-10 is already resolved by D25/D35; unresolved OQ-PR-01..09 and
OQ-PR-11..15 remain product/accounting/legal gates where applicable. A checked content checklist does
not authorize live money; approval and the implementation/evidence gates remain separate.

## 3. Contract and trace validation

```powershell
$env:npm_config_cache = 'E:\temp\ever-now-010-redocly-cache'
npx --yes @redocly/cli@2.49.0 lint specs/010-durable-payment-rail/contracts/openapi.yaml --extends recommended
node specs/010-durable-payment-rail/tools/validate-trace.mjs
```

OpenAPI lint must have zero errors; any intentional warning must be documented and resolved before
Ready. The executable gate must print `TRACE_OK FR=78 SC=34 tasks=134 checklist=92
traced_tasks=134 OQ=15 US=8`. It fails on duplicate/gapped FR/SC/OQ/US definitions,
missing/orphan trace/tasks/checklist/index rows, invalid task ranges, nonexistent task references,
route/operation/type drift or any task absent from the trace; printing unique id lists is not accepted
as coverage proof.

## 4. Required red-first controls before implementation

The first implementation commit must add failing tests that prove the current gap on its exact base:

1. a provider-affecting command can post a final-looking ledger fact while `FakeRail` receives zero calls;
2. Transfer + Payout discharges the same seller liability twice under the current mapping;
3. RefundSettled leaves the provider asset unchanged;
4. generic worker permanent/unknown errors are retried indefinitely;
5. webhook/reconciliation handlers do not exist;
6. a known-dirty equal-and-opposite provider-position mismatch fools a blended balance comparison;
7. a provider-success/domain-race can be relabeled generic failure or success instead of retaining
   the external fact and creating one compensation break;
8. actor agents can be collapsed into their funding operator, bypass a mandate/cap/approval, or
   receive a hosted action URL that only the operator may complete;
9. UI, REST, assistant and MCP paths can diverge instead of invoking the same action contract;
10. a reused provider event id with different bytes, a pre-binding notification and an unsafe
    post-idempotency-horizon create retry are not fail-closed;
11. provider-initiated reversals/fees/disputes can be forged as authenticated user operations;
12. a plain self-host either silently selects fake money or fails all non-money readiness; and
13. a dirty provider disable can strand historical obligations, or a clean full-disable can leave a
    route/job/schedule/service registered;
14. 32 distinct caller keys can create more than one provider/domain effect for one server-derived
    single-shot generation, or the guard can incorrectly block the next legitimate generation; and
15. a fixed authorization duration/job clock can permit capture at/after the provider's authoritative
    `capture_before` or after cancel/release;
16. a hold can be admitted even though `capture_before` cannot cover close plus guard, or D36's
    configured-lead/concrete-slot disclosure can be omitted or mistaken for that hold horizon;
17. failed card refund can restore seller/fee earnings, leak its budget reservation or close buyer
    debt without a selected-provider hosted-beneficiary bank-push settlement;
18. refund/dispute/chargeback/alternative-refund allocation can reimburse one capture twice, fail to
    release reversed principal, count provider fee as buyer principal or hide a double principal debit;
19. pending customer refund status can be treated as provider asset truth, an early provider debit
    can be posted again at settlement, or non-posting `rail:platform` can double-count its children;
20. D74 cancel/refusal/no-show/reclaim can use the wrong boundary, runner-up or delta price;
21. floor/bankers rounding, ordinary cost itemization or non-elected Instant Payout fee can pass;
22. queued-only D4 notification, truncated bid log or missing disclosure can pass adapter parity;
23. provider entity can use an unapproved capability or non-`EVER NOW` descriptor;
24. private successes/errors can be cacheable or RFC 7807 can admit arbitrary provider/internal/PII;
25. notification acknowledgement can drift from `{platform_entity}` or reuse persisted lifecycle type;
26. unequal DB targets/direct application-role ledger writes can start/succeed; and
27. below-minimum time sale or initial USD rank entry, wrong-lane/tranche, year-scaffold or unresolved
    per-minute money claims can pass.

Keep each known-dirty control or mutation. A future green test with no demonstrated ability to catch
its defect is not acceptance evidence.

## 5. Deterministic fake-rail implementation verification

Once implemented, use an isolated real PostgreSQL database and the actual API/worker binaries.
Exact target names may be refined by tasks, but required suites are:

```powershell
cargo test -p ever-now-payments-api
cargo test -p ever-now-plugin-payments-fake
cargo test -p ever-now-worker payment
cargo test -p ever-now-integration-tests --test payment_operations
cargo test -p ever-now-integration-tests --test payment_reconciliation
```

The report must include selected/executed/skipped/retried counts and exact DB/schema identity. It
must prove:

- exact replay and one-field conflict;
- 32 identical and 32 conflicting concurrent requests;
- kill/restart at every operation/call/result/response boundary;
- action-required, pending, decline, retry, permanent, ambiguity and reversal;
- non-money `setup_instrument` and `onboard_payee` operations;
- duplicate/out-of-order/missing notifications;
- pre-binding/orphan notification recovery, event-id/digest conflict and safe retry-horizon break;
- distinct execution, provider-outcome and application/compensation state;
- 32 distinct-key same-effect races, incompatible conflicts and one valid next generation;
- provider-authoritative hold `capture_before`, DB-time before/at/after boundary and close/capture/
  release race behavior plus admission close+guard coverage; separately, D36 over-cap configured
  lead/missing concrete start-end/working-availability mutations;
- an agent actor, accountable/funding operator, mandate, per-operation and aggregate caps, expiry,
  revocation, approval threshold and concurrent-spend enforcement;
- immutable many-to-many source allocations and provider observations;
- reversible capture-level refund/dispute/chargeback/alternative-refund allocation budget, selected-
  provider hosted-beneficiary bank push, separate principal/fee observations and authoritative
  provider available/pending-outbound/reserved balance positions;
- D72 ceiling/ordinary-cost/Instant-Payout fee rules and per-entity `EVER NOW` descriptor;
- fixed whole-period 15m/30m plus hour/day/week/month shapes, exact week/month tranches, D74
  cancellation/refusal/no-show/reclaim and zero year/per-minute-money overclaim;
- provider `disabled_for_new`/drain/clean-full-disable lifecycle;
- delivered D4 operator notification receipt/failure, complete bid log and disclosure parity;
- exact `DATABASE_URL`/`LEDGER_DATABASE_URL` equality and least-privilege ledger-role denial;
- per-position balance known-dirty control;
- exact domain/operation/attempt/provider-object/ledger/job/outbox/audit cardinalities.

Fake results are labeled `simulated`; they cannot satisfy SC-007.

## 6. Browser/API proof

Build clean release artifacts first; do not reuse existing `target/` or `dist/`.

Run with authentication required and controlled test-only mail/clock:

```powershell
pnpm --filter @ever-now/web exec playwright test e2e/release/payment-rail.spec.ts e2e/release/payment-time-presets.spec.ts e2e/release/payment-cancellation-refusal-reclaim.spec.ts e2e/release/agent-commerce.spec.ts e2e/release/agent-buyer-commerce.spec.ts e2e/release/seller-onboarding-payout.spec.ts --retries=0
```

Required cases:

- owner action-required/return/status success after server re-read;
- forged success query, abandoned tab and missing return;
- wrong owner/entity/rail and expired action;
- no-store on every private success/shared error, closed RFC 7807 and planted cache/privacy assertions;
- provider completion through notification and through pull reconciliation;
- pending/failed refund and payout copy matches actual operation/ledger state;
- the same action contract and stable error/idempotency semantics through UI, REST, assistant and
  MCP, including D35/D50 disclosure version/source, agent-versus-operator authorization, complete
  bid log, delivered notification and hosted-action handoff;
- all six fixed whole-period MVP presets, below-15-minute refusal, D74 timing/refusal/no-runner-up/
  full-price reclaim, correct week/month tranches and explicit year/per-minute deferral;
- one MCP agent-buyer bid through approval/forced-SCA operator web, provider re-read, exact slot/bid
  result, delivered notice and full log without quote/operation/actor drift;
- one human-seller hosted onboarding/standing/first-payout pending→settled/failed browser journey with
  zero bank/identity data in Ever Now;
- provider success with inadmissible domain continuation displays `money moved / compensation
  pending`, never generic success or failure.

The report identifies the exact release artifact SHA/digest and retains traces on failure.

## 7. Protected Stripe test-mode acceptance

This step runs only in the approved protected environment. Do not enter card numbers or inspect
secret values. The harness supplies provider-owned test fixtures/CLI forwarding and records only
sanitized object/status/timing evidence.

Required journey through the actual operation executor and reconciler:

1. SetupIntent-backed operator instrument mandate and exact-key recovery without Ever Now receiving
   instrument data;
2. connected-payee onboarding/status through `onboard_payee` without Ever Now receiving identity data;
3. authorize → persist inspected `capture_before` → exact-key retry → release;
4. authorize → capture before boundary, then at/after-boundary no-capture controls;
5. direct capture → pending/settled refund;
6. signed notification → protected receipt locator → object re-read → one result application;
7. duplicate/out-of-order/missing/pre-binding notification recovery, including event-id/digest
   conflict rejection;
8. an approved operator-funded agent action inside mandate/caps and a rejected/revoked/over-cap
   control with no provider call;
9. Connect transfer against exact immutable source allocations;
10. payout request/status/failure path if OQ-PR-01/03 and provider fixtures allow it;
11. provider-initiated reversal/dispute/fee observation; and
12. provider/ledger position reconciliation, including pending balance transactions;
13. failed card-refund→authorized selected-provider bank push with wrong-beneficiary controls, plus
    refund↔dispute reversible-budget and early-debit/settlement-debit position controls;
14. hold admission close+guard refusal and D66 `EVER NOW` descriptor/config inspection; and
15. ordinary/Instant Payout fee and D72 ceiling worked controls.

If the credential/fixture is absent, the provider lane reports `not_run` and the required aggregate
fails. A test returning success after an early skip is forbidden.

## 8. Migration and restart proof

Apply all additive migrations to:

- empty PostgreSQL;
- a normalized previous-release fixture;
- the already-migrated schema a second time.

Restart API/worker between requested operation and provider result. Verify no lost operation and no
duplicate effect. The migration report must show deleted rows = 0, fabricated provider bindings = 0,
and explicit counts for simulated/unresolved legacy rows. Install and migrate each plugin independently.
On a clean/no-obligation install, full disable removes every declared surface. With a seeded old
refund/dispute/receipt/cursor, disable must stop new routing but retain drain-only historical
notification/inspection/reconciliation until zero-open-obligation proof. Also prove the additive
ledger-owned schema/role, canonical-equal one-pool transaction, unequal target refusal and denied
direct application-role write.

## 9. Reconciliation acceptance

For each rail/entity/currency/position record:

- provider snapshot amount;
- ledger amount;
- difference;
- cursor interval and event count;
- operation/object discrepancies;
- opened/resolved break ids.

Plant an equal positive difference in one position and equal negative difference in another. The
per-position comparator must fail even though the blended total is zero. Then repair through a
verified linked operation/approved adjustment path and rerun to zero.

## 10. Self-host and plugin/action-parity proof

Start the canonical app + PostgreSQL composition with no payment provider configured. Rank and
time-operation flows plus base readiness must work while money actions return the specified
money-disabled response; no fake provider is silently selected. Then opt into simulated mode
explicitly and prove all money evidence is labeled `simulated`. Finally, in a protected live-mode
configuration with one required setting omitted, prove money action/readiness fails closed without
making the non-money app unavailable.

For one representative owner action and one operator-funded agent action, capture the canonical
action request/result/error/idempotency fields observed through UI, REST, assistant and MCP. All four
must reach the same action-layer implementation and preserve actor, accountable operator, funding
operator, authorization decision, D35/D50 disclosure version/source and correlation ids. Adapter-specific provider objects and hosted
action URLs must not leak to unauthorized agent/public projections.

## 11. Definition of done

The feature remains not verified if any applicable product/accounting question, migration, DB,
browser, real-provider, reconciliation, privacy, crash/race or fail-closed CI result is missing,
skipped, pending, cancelled, timed out or tied to a different SHA/artifact. Update the roadmap only
to the evidence level actually attained. Completion additionally requires independent payment-plugin
registration/migration/disable proof, action parity, mandate/cap/approval proof, self-host modes,
protected notification recovery, append-only provider observations and the three-axis state model.
It also requires server-derived effect-generation uniqueness and provider-authoritative hold-expiry
proof; shared reimbursement/alternative-refund/provider-position truth; six whole-period MVP presets;
D74/fee/descriptor/delivery/disclosure proof; drain-only retirement; closed no-store contracts; and
one-target/least-privilege ledger proof. Caller idempotency, a fixed network window, fake provider,
year scaffolding or unresolved per-minute settlement claim is insufficient.

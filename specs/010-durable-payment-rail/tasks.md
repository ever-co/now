---
description: "Dependency-mapped implementation and verification tasks for durable payment-rail execution"
---

# Tasks: Durable payment-rail execution and reconciliation

**Input**: Approved documents in `specs/010-durable-payment-rail/` and exact clean implementation base.

**Tests are mandatory**: D23 and Draft 008 require unit/property, real PostgreSQL, concurrency,
crash-boundary, browser, provider and reconciliation proof. Every absence/privacy assertion retains
a known-bad control.

## Format

`- [ ] T### [P?] [US?] Action with exact source/test surface and acceptance.`

- `[P]` means safe parallel ownership with no shared file/state dependency.
- `[US#]` maps to `spec.md` user stories. Foundation/approval-gate tasks omit it.
- No task authorizes live credentials, real money or an unapproved finance mutation.

## Organization and independent closure

Tasks follow the repository Spec Kit template: approval gates and genuinely shared foundations first,
then one phase per user story, followed by cross-story release/evidence gates. Shared and final tasks
omit story tags; their FR/SC relationships remain explicit in `traceability.md`.

| Story | Functional closure | Release escalation |
|---|---|---|
| US1 a money-backed action survives every crash boundary | T028, T058, T062–T073 | T124, T127 |
| US2 customer action and browser return never forge payment success | T061, T074–T076 | T126, T131 |
| US3 webhooks and polling converge on the same verified fact | T047, T050, T075, T077–T078, T080–T087 | T126–T129 |
| US4 refunds, seller transfers and payouts remain truthful | T041, T053, T088–T094, T096–T101 | T125, T127, T130 |
| US5 rail and merchant-entity changes never rewrite history | T050, T102–T105 | T132–T134 |
| US6 finance can operate breaks without inventing money facts | T044, T047, T106–T109 | T126 |
| US7 an agent spends only inside its operator's mandate | T110–T117 | T124, T127 |
| US8 a self-hoster can prove the rail without accidental live money | T048, T052, T118–T123 | T124, T132–T134 |

A story may close its functional scope from its own phase plus shared foundations. Real-provider,
whole-release and cross-story claims additionally require the named final escalation tasks.

## Phase 1: Accounting, analysis and approval gates

**Purpose**: Resolve all fifteen OQs, harden the validator, rerun final analysis and freeze one
approved compatibility interval before implementation.

- [ ] T001 Record OQ-PR-01 remaining D3 thresholds/guards/frequencies and non-USD minimums in `specs/010-durable-payment-rail/{spec.md,data-model.md,contracts/openapi.yaml}` while preserving D55's ruled $5 USD minimum, seller-paid 1.5% Instant Payout and Ever Now-absorbed ordinary costs; no silent default.
- [ ] T002 Record OQ-PR-02 selected bank-push provider/rail/corridor, hosted beneficiary/destination verification, consent, two-person authority, retry/recovery and SLA in `specs/010-durable-payment-rail/{spec.md,quickstart.md,tasks.md}` and `docs/operations/payment-reconciliation.md`; add the exact approved live-adapter path to T100/T091/T127 before T018, with no bank details in Ever Now.
- [ ] T003 Record OQ-PR-03 launch entity/corridor/currency/tax plus Stripe holding/segregation/week-month-tranche/late-refund and alternative-refund-provider approval in `specs/010-durable-payment-rail/{spec.md,research.md}` and `docs/product/money-and-fees.md`; keep live capture lane disabled or specify the licensed fallback when capability is absent, with no credential value in Git.
- [ ] T004 Record OQ-PR-04 raw-notification retention/encryption/deletion policy in `specs/010-durable-payment-rail/{spec.md,data-model.md}` and `docs/operations/payment-reconciliation.md`.
- [ ] T005 Obtain OQ-PR-05 accounting/legal-ownership approval and freeze worked transfer-versus-payout/refund entries in `specs/010-durable-payment-rail/{research.md,data-model.md}` plus `docs/architecture/ledger-and-money-path.md` before code.
- [ ] T006 Record OQ-PR-06 Stripe test cadence/protected environment/required-not-run policy in `specs/010-durable-payment-rail/{spec.md,quickstart.md}` and `.github/workflows/ci.yml` design notes.
- [ ] T007 Record OQ-PR-07 `finance_reconcile`/two-person authority in `specs/010-durable-payment-rail/{spec.md,contracts/openapi.yaml}`; keep mutation routes marked disabled until approved.
- [ ] T008 Prove/classify existing provider-looking history for OQ-PR-08 in `specs/010-durable-payment-rail/research.md` and a retained `artifacts/payment-rail/legacy-classification.json`; real facts stop backfill and require a separate provider-export plan.
- [ ] T009 Record OQ-PR-09 hosted/SCA reservation and inadmissible-success compensation in `specs/010-durable-payment-rail/{spec.md,data-model.md}` and the owning rank/auction spec.
- [ ] T010 Cite D25/D35's resolved full-charge refund law for OQ-PR-10 in `specs/010-durable-payment-rail/{spec.md,checklists/requirements.md}`; leave only allocation/clawback open.
- [ ] T011 Record OQ-PR-11 guest/staff real-money boundary in `specs/010-durable-payment-rail/{spec.md,quickstart.md}` and `docs/operations/payment-reconciliation.md`.
- [ ] T012 Record OQ-PR-12 delegated cap reservation/period/refund/approval semantics in `specs/010-durable-payment-rail/{spec.md,data-model.md,contracts/openapi.yaml}`.
- [ ] T013 Obtain OQ-PR-13 accounting/legal approval for post-settlement clawback/future-offset/loss entries in `specs/010-durable-payment-rail/{spec.md,research.md,data-model.md}` and the versioned ToS dependency.
- [ ] T014 Resolve OQ-PR-14 in `specs/010-durable-payment-rail/{spec.md,research.md,data-model.md}` and `docs/product/money-and-fees.md`: choose delayed Tier-2 transfer eligibility or approve the exact reversal/receivable/loss path for free pre-start cancellation before implementing that lane.
- [ ] T015 Resolve OQ-PR-15 in `specs/010-durable-payment-rail/{spec.md,research.md,data-model.md}` and `docs/product/auction-mechanics.md`; until approved otherwise, keep `crates/integration-tests/tests/payment_slot_presets.rs` and `apps/web/e2e/release/payment-time-presets.spec.ts` on fixed whole-period 15m/30m charges and fail any per-minute settlement/unused-remainder claim.
- [ ] T016 After every OQ/normative correction, run `specs/010-durable-payment-rail/tools/validate-trace.mjs` and extend it in place to validate OQ-PR-01..15, exact US1..US8 phase/Goal/Independent-Test/Tests/Implementation/Checkpoint anchors, one-line semantic task identities and closure sets, exact OpenAPI operation ids/routes, notification type distinction, index row, requirement/task/checklist/trace sets and authority-range mappings; an ID swap, multiline task negation, closure substitution and fixture mutation for every class must fail before T018 approval.
- [ ] T017 After T001–T016, run final Spec Kit analysis, Redocly lint and executable trace/sequence checks from `specs/010-durable-payment-rail/quickstart.md`; resolve every uncovered requirement/contract error before approval and rerun after each normative edit.
- [ ] T018 After T001–T017, obtain approval of the resolved `specs/010-durable-payment-rail/spec.md`; freeze FR/SC/OQ ids and record the compatibility interval in `checklists/requirements.md` without removing old surfaces. Any later normative correction reopens approval and requires rerunning T016, T017 and T018.

**Checkpoint**: T001–T017 are complete and T018 records approval/freeze. Normative edits reopen
T016–T018.

## Phase 2: Immutable RED controls and shared foundation

**Purpose**: Preserve exact-base RED provenance and implement only primitives consumed by multiple
stories: contracts/schema, effect identity, ledger/allocation vocabulary, one database target/role,
break/observation/outbox stores, private response middleware, plugin/config/entity capabilities,
provider positions, executor and deterministic fake rail.

- [ ] T019 [P] Add `crates/integration-tests/tests/payment_rail_missing_execution.rs`, proving a current provider-affecting command posts a final-looking ledger entry while a counting `FakeRail` receives zero calls; bind RED to the exact base SHA.
- [ ] T020 [P] Add `crates/ledger/tests/payment_position_known_dirty.rs`, proving current `Transfer` + `Payout` double-discharges seller entitlement and `RefundSettled` leaves provider asset unchanged.
- [ ] T021 [P] Add `crates/worker/tests/payment_job_poison.rs`, proving unknown/permanent jobs repeat without terminal classification/last-error evidence.
- [ ] T022 [P] Add `crates/api/tests/payment_notification_missing.rs`, proving no signed raw route/provider re-read exists and no missed-event cursor converges.
- [ ] T023 [P] Add equal-and-opposite known-dirty fixture `crates/integration-tests/fixtures/payment_reconciliation/zero_blend.json` that a blended comparator misses.
- [ ] T024 Record RED commands, DB/schema/SHA, expected failure and mutation ability in `artifacts/payment-rail/known-dirty-controls.json`; never weaken/delete/gate those probes.
- [ ] T025 Add/extend the provider-vocabulary AST/text guard plus a known-dirty fixture under `tools/guards/`; CI must prove the guard fails on provider terms in the core contract.
- [ ] T026 [P] Add rail-neutral operation kind/state/outcome/continuation value types in `crates/core/src/payment_operation.rs`, export from `crates/core/src/lib.rs`, and reject invalid/retrograde transitions with property tests.
- [ ] T027 Add versioned canonical request encoding/fingerprint in `crates/core/src/payment_operation.rs`, reusing the landed shared idempotency utility only after its exact SHA review; golden vectors cover every FR-003 field.
- [ ] T028 Add server-derived `effect_type/subject/generation` to `crates/core/src/payment_operation.rs` and `crates/db/migrations/*payment_effect_identity*.sql`; allocate under the locked aggregate and enforce permanent one-effect uniqueness while keeping caller keys as replay identity.
- [ ] T029 Add core rail-neutral operation/attempt/provider-binding/receipt/reconciliation/break migrations under `crates/db/migrations/` and register every file in the ordered migration registry.
- [ ] T030 Add SQL constraints/triggers/indexes in `crates/db/migrations/*payment_operation*.sql` for immutable request/dual-principal/allocation fields, valid rail/entity/currency relations, monotonic states, unique scope keys and reclaimable leases.
- [ ] T031 Add empty/previous/rerun schema tests under `crates/db/tests/payment_operation_schema.rs`, including mutation attempts that bypass application code.
- [ ] T032 Implement `crates/db/src/payment_operations.rs` create/get/claim/finish/retry primitives with compare-and-set SQL; no generic read-modify-write race.
- [ ] T033 Implement generic operation/balance run/difference/break stores in `crates/db/src/payment_reconciliation.rs`; provider event receipt/cursor storage remains plugin-owned and each page+cursor commit together through the contract.
- [ ] T034 [P] Add opaque instrument/mandate/payee-standing and notification-locator tables under `crates/plugins/payments-stripe/migrations/`; `crates/plugins/payments-stripe/tests/schema_privacy.rs` rejects raw card/bank/document/client-secret columns and fixtures.
- [ ] T035 Add key hashing/provider-key derivation in `crates/core/src/payment_operation.rs`; golden tests prove stability, cross-rail difference and no raw key in Debug/serde/log fixtures.
- [ ] T036 Extend `crates/contracts/payments/src/lib.rs` with `RailOutcome<T>`, action-required, provider-pending and ambiguity/mismatch classes while preserving current methods through versioned adapters.
- [ ] T037 Add hosted action, non-money setup/onboarding, payee standing and transient-safe serialization in `crates/contracts/payments/src/lib.rs`; `crates/contracts/payments/tests/privacy.rs` rejects provider vocabulary and secret-bearing Debug output.
- [ ] T038 Add object/event inspection, event page/cursor, balance snapshot and safe-create recovery capability/horizon methods to `PaymentRail` in `crates/contracts/payments/src/lib.rs`; unsupported compatibility errors are terminal/observable.
- [ ] T039 [P] Add position/allocation/observation value types in `crates/ledger/src/payment_positions.rs` and entry builders in `crates/plugin-host/src/payment_entries.rs`, preserving rail/entity/currency dimensions and old history.
- [ ] T040 Separate provider request from confirmed hold/release/capture facts in `crates/core/src/ports.rs` and `crates/plugin-host/src/apply.rs`; compatibility adapter emits no final external entry before result.
- [ ] T041 Add `crates/db/src/payment_allocations.rs` and source-allocation constraints in `crates/db/migrations/*payment_operation_allocation*.sql`; verified capture/settlement/earning sources, exact sums and cumulative rail/entity/currency limits gate refund/transfer/reversal/batched payout.
- [ ] T042 [P] Resolve exactly `DATABASE_URL`/`LEDGER_DATABASE_URL` and enforce canonical target equality in `crates/api/src/startup.rs` and `crates/worker/src/startup.rs`; `crates/integration-tests/tests/payment_database_target.rs` uses one pool/transaction when equal and refuses before work without printing URLs when unequal.
- [ ] T043 Add ledger-owned PostgreSQL schema/role/grants in `crates/db/migrations/*ledger_role*.sql`; extend `crates/integration-tests/tests/payment_database_target.rs` to prove exact env resolution, canonical-equal one pool/transaction, unequal fail-before-work and denied direct application-role ledger writes.
- [ ] T044 Implement break creation/dedupe/link/resolution in `crates/db/src/payment_breaks.rs` and sanitized read-only `crates/cli/src/payment_breaks.rs`; document in `docs/operations/payment-reconciliation.md`.
- [ ] T045 Implement the append-only observation store and idempotent generic application primitive in `crates/db/src/payment_observations.rs` and `crates/worker/src/payments/apply_observation.rs`; provider payout reversal/dispute/chargeback/fee/reserve/adjustment applies once without fabricated actor and links any authorized response operation.
- [ ] T046 [P] Add safe outbox facts in `crates/plugin-host/src/payment_outbox.rs` and duplicate/order/replay/privacy tests in `crates/plugin-host/tests/payment_outbox.rs`.
- [ ] T047 Apply private-response `Cache-Control: no-store` middleware and closed RFC 7807 serialization in `crates/api/src/middleware/private_no_store.rs` and `crates/api/src/problem.rs`; base middleware/problem tests cover representative private success/shared error with planted provider/internal/PII extensions rejected; T126 performs the all-route final matrix after every route exists.
- [ ] T048 Update `crates/plugins/payments-stripe/src/lib.rs` to declare/register MoneyExecute/HttpOutbound/DbOwnSchema/PluginRoute/JobsEnqueue/ScheduleCron surfaces and `crates/api/src/plugins.rs` migration composition; `crates/api/tests/payment_plugin_surfaces.rs` proves clean-install registration and full disable withdraw every declared surface. Historical-obligation drain/refusal acceptance belongs to T105 and cannot block this foundation.
- [ ] T049 Extend `crates/plugins/payments-stripe/src/config.rs` and `crates/plugins/payments-stripe/migrations/` for per-entity opaque bindings, webhook-secret env name, API/account/config version and safe retry horizon; reject literal secrets/unresolved entities/no-provider fallback.
- [ ] T050 Add `crates/plugins/payments-stripe/tests/entity_binding.rs` cross-entity/rail/reference/disabled-default controls; historical operations remain on original config/credential version after default change.
- [ ] T051 Extend `crates/plugins/payments-stripe/src/config.rs` and `crates/plugins/payments-stripe/tests/entity_binding.rs` with per-entity provider approval/capability configuration evidence, marketplace disclosure and D66 `EVER NOW` descriptor inspection; missing/normalized-mismatch evidence keeps affected live actions disabled and opens one break.
- [ ] T052 Add `crates/api/tests/payment_mode_config.rs` startup/action guards: plain no-provider boots money-disabled, live invalid refuses readiness/actions, fake requires explicit demo and never fallback.
- [ ] T053 Add rail-neutral provider balance transactions/positions in `crates/contracts/payments/src/lib.rs`, `crates/ledger/src/payment_positions.rs` and `crates/plugins/payments-stripe/src/reconciliation.rs`; `rail:platform` is non-posting, and `crates/integration-tests/tests/payment_pending_balance_positions.rs` proves both early-provider-debit and settlement-provider-debit fixtures post each fact once while customer status cannot infer available/pending-outbound/reserved movement.
- [ ] T054 Implement the executor service under `crates/worker/src/payments/executor.rs`: lease, exact request, network call outside transaction, attempt append, typed outcome and CAS state.
- [ ] T055 Implement capped backoff/jitter, pending/ambiguity scheduling and break threshold in `crates/worker/src/payments/policy.rs`; permanent/declined/expired-safe-create work never re-enters generic retry.
- [ ] T056 Implement the shared verified-result application transaction under `crates/worker/src/payments/apply_result.rs`; re-lock operation/domain, compare every immutable field and commit domain/ledger/audit/outbox/operation together.
- [ ] T057 Add `operation.execute`/`operation.inspect` typed handlers in `crates/worker/src/payments/mod.rs` and `crates/worker/src/jobs.rs`; update generic job last-error/classification behavior there without removing existing `auction.close`/`escrow.release` handlers.
- [ ] T058 Add `crates/worker/tests/payment_executor.rs` unit/real-Postgres cases for two workers, expired lease, slow first worker, rollback, lost response and terminal replay with exact attempt/job cardinalities.
- [ ] T059 [P] Add scripted outcome persistence/counts in `crates/plugins/payments-fake/src/scripted.rs` for action, pending, ambiguity/lost-response, decline, retry, permanent, mismatch, reversal and inspection.
- [ ] T060 [P] Add event pagination/dedupe/order/drop and position balances in `crates/plugins/payments-fake/src/reconciliation.rs`; inject deterministic clock/cursor, never sleeps.
- [ ] T061 [P] Add simulated expiring operator-only action tokens in `crates/plugins/payments-fake/src/actions.rs`; `crates/plugins/payments-fake/tests/actions.rs` refuses agent/wrong owner/replay/expiry.

**Checkpoint**: T019–T061 are green and schedulable without any later story implementation; retained-
obligation drain and all-route/release aggregates remain in their owning later phases.

## Phase 3: User Story 1 - A money-backed action survives every crash boundary (Priority: P1)

**Goal**: Converge one immutable operation/provider/domain result through replay, crashes, concurrency, authoritative deadlines and real rail execution.

**Independent Test**: Run same-key/distinct-key PostgreSQL races, kill/restart, inadmissible-result, rank/auction and hold-boundary controls.

### Tests for User Story 1

- [ ] T062 [US1] Add exact replay and every-one-field-conflict tests in `crates/integration-tests/tests/payment_operations.rs` against real PostgreSQL.
- [ ] T063 [US1] Extend `crates/integration-tests/tests/payment_operations.rs` with 32-way identical/conflicting races and exact operation/provider/domain/attempt/ledger/job/outbox/audit cardinalities.
- [ ] T064 [US1] Build subprocess kill/restart harness `crates/integration-tests/tests/payment_crash_matrix.rs` across operation commit/call/response/result/API-response boundaries; all converge with the same key/result.
- [ ] T065 [US1] Add `crates/integration-tests/tests/payment_provider_success_domain_inadmissible.rs`; provider success + external ledger fact remain, stale domain continuation stays unapplied, one break/compensation intent commits, safe status says money moved/compensation pending and replay is exact.
- [ ] T066 [US1] Add `crates/integration-tests/tests/payment_distinct_key_effect_race.rs`: 32 distinct keys for one rank/hold/capture generation produce one operation/call/domain result, incompatible fingerprints conflict, and a server-issued next bid/reclaim generation subsequently succeeds once.
- [ ] T067 [US1] Add fake plus protected Stripe boundary/race proof in `crates/integration-tests/tests/payment_hold_expiry.rs` and `crates/integration-tests/tests/stripe_payment_rail.rs`: capture before deadline succeeds once; at/after expiry, provider cancel/release and close/capture races issue zero late captures, create no winner/slot and fail if a fixed duration/job clock is substituted.
- [ ] T068 [US1] Record fake results as `provider_mode=simulated` in `artifacts/payment-rail/evidence.json`; mutation control fails if relabeled external.

### Implementation for User Story 1

- [ ] T069 [US1] Implement exact-key authorize/capture/release/refund/transfer/payout adapters in `crates/plugins/payments-stripe/src/rail.rs`; `crates/plugins/payments-stripe/tests/stripe_outcomes.rs` covers ambiguous network/5xx exact request+key and inspect-or-break after recovery horizon.
- [ ] T070 [US1] Migrate `crates/plugins/ranks/src/service.rs` to operation creation/result continuation; freeze D55's separate $5 USD rank-entry policy, refuse a below-entry initial claim before provider work, make no seller transfer, and prove one paid claim plus exact replay/conflict and real-rail status.
- [ ] T071 [US1] Migrate hold-lane authorize/install-leader/outbid release/close capture in `crates/plugins/auction/src/service.rs`; two-bid/close/expiry races reconcile once.
- [ ] T072 [US1] Extend `crates/contracts/payments/src/lib.rs`, `crates/db/src/payment_operations.rs`, `crates/plugins/payments-fake/src/lib.rs` and `crates/plugins/payments-stripe/src/rail.rs` with provider-authoritative `AuthorizationWindow { capture_before, observed_at }`; persist it on the exact hold/object, gate capture by database time and inspect when absent/near/crossed rather than using fixed windows.
- [ ] T073 [US1] Extend seller/listing validation in `crates/plugins/auction/src/service.rs` and hold admission in `crates/worker/src/payments/apply_result.rs`: require D36 `max_lead_time <= slot_duration`, freeze/disclose concrete start/end after working-availability adjustment, and independently require authoritative `capture_before >= scheduled_close + guard`; add over-cap-lead/missing-disclosure/absent/near/insufficient/deadline-change races to `crates/integration-tests/tests/payment_hold_expiry.rs` and prove zero invalid admission/late capture.

**Checkpoint**: US1 functional scope is independently evidenced; another story's green tests cannot
substitute for its declared journey.

## Phase 4: User Story 2 - Customer action and browser return never forge payment success (Priority: P1)

**Goal**: Make hosted setup/onboarding/SCA and private status resume authoritative only after provider re-read.

**Independent Test**: Forge returns, action state and actor/operator scope; only the exact inspected operation progresses.

### Tests for User Story 2

- [ ] T074 [US2] Add RED-first hosted-action/return attack cases in `crates/plugins/payments-stripe/tests/actions.rs`; only after they fail, implement hosted SetupIntent/MIT/SCA/payee-onboarding and inspection in `crates/plugins/payments-stripe/src/actions.rs`. No Ever Now request accepts PAN/CVC/bank/document bytes, forged/off-site return state never progresses money, and only the operator receives an action URL.

### Implementation for User Story 2

- [ ] T075 [US2] Add actor/operator-scoped no-store status/resume in `crates/api/src/actions/payment_operations.rs` and `crates/api/src/routes/payment_operations.rs` from `specs/010-durable-payment-rail/contracts/openapi.yaml`; forged/off-site return only re-reads/refuses and agent gets no operator URL.
- [ ] T076 [US2] Build no-store action/pending/declined/success/refund/payout/compensation status in `apps/web/src/routes/payment-operation/[id].tsx`; agent actor never receives operator action URL or trusts query state.

**Checkpoint**: US2 functional scope is independently evidenced; another story's green tests cannot
substitute for its declared journey.

## Phase 5: User Story 3 - Webhooks and polling converge on the same verified fact (Priority: P1)

**Goal**: Make signed notification, inspection, cursor and balance reconciliation converge without gaps or secret leakage.

**Independent Test**: Replay duplicate/reordered/missing/pre-binding events, cursors and provider positions through restart/rate-limit mutations.

### Tests for User Story 3

- [ ] T077 [US3] Add `crates/integration-tests/tests/payment_reconciliation_convergence.rs`, proving notification/no-notification/pull use byte-equivalent result application and cannot regress terminal state.
- [ ] T078 [US3] Add RED-first `crates/plugins/payments-stripe/tests/notifications_http.rs` for malformed/oversized/stale/wrong-secret/wrong-entity/duplicate/order/id-digest-conflict/privacy using generated keys; prove failure before T081 and never reveal values.
- [ ] T079 [P] [US3] Add secret-free mismatch/recovery fixtures under `crates/integration-tests/fixtures/payment_provider/` for notification/poll/balance/pre-binding/orphan/horizon cases.
- [ ] T080 [US3] Add `crates/integration-tests/tests/payment_notification_prebinding.rs`: raw body may expire after receipt, protected locator still re-reads/binds exact metadata, same event id/different digest and orphan each open one break, and expired safe-create horizon never re-creates.

### Implementation for User Story 3

- [ ] T081 [US3] Register bounded raw route `/p/payments-stripe/{platform_entity}/notifications` from `crates/plugins/payments-stripe/src/{lib.rs,notifications.rs}`; verify exact bytes/timestamp/entity secret, durable locator+receipt before 2xx, duplicate no-op and same-id/different-digest break.
- [ ] T082 [US3] Map verified events/objects to rail-neutral outcomes/observations in `crates/plugins/payments-stripe/src/events.rs`; event JSON cannot directly create domain/ledger facts and pre-binding/orphan locators remain retrievable.
- [ ] T083 [US3] Implement Stripe event cursor/overlap and platform+connected/reserve/fee balance snapshots in `crates/plugins/payments-stripe/src/reconciliation.rs`; pagination/rate retry commits receipt page+cursor without gaps.
- [ ] T084 [US3] Implement bounded stale operation/object sweep in `crates/worker/src/payments/reconcile_operations.rs`; lease, inspect/exact-safe-key recovery and break after horizon, never repeated create for pending/unknown.
- [ ] T085 [US3] Implement event reconciliation orchestration in `crates/worker/src/payments/reconcile_events.rs`; call plugin cursor contract, overlap/dedupe, cursor-lag alarm and atomic page receipt+cursor.
- [ ] T086 [US3] Implement position comparison/differences in `crates/worker/src/payments/reconcile_balances.rs`; zero-blend fixture opens each rail/entity/currency/on-or-off-balance difference.
- [ ] T087 [US3] Rename the HTTP model to `NotificationAcknowledgement`/`disposition` and keep persisted `processing_status` distinct in `specs/010-durable-payment-rail/contracts/openapi.yaml`, `crates/plugins/payments-stripe/src/notifications.rs` and `crates/plugins/payments-stripe/tests/notifications_http.rs`; canonical `{platform_entity}` route/operation id must match every artifact.

**Checkpoint**: US3 functional scope is independently evidenced; another story's green tests cannot
substitute for its declared journey.

## Phase 6: User Story 4 - Refunds, seller transfers and payouts remain truthful (Priority: P1)

**Goal**: Post provider facts once and execute transfer/payout/refund/alternative-refund accounting without double discharge.

**Independent Test**: Run worked ledger and reversible-budget races, D74 outcomes, alternative-refund and source-allocation invariants.

### Tests for User Story 4

- [ ] T088 [US4] Add `crates/ledger/tests/payment_lifecycle_properties.rs` for $100/$105/$90/$15, seller-earned→available, D72 ceiling examples/mutations, partial/post-settlement refund, one week/all weekly-month tranches, batched payout, ordinary versus Instant Payout fee, provider reserve/adjustment and multi-currency end balances.
- [ ] T089 [US4] Add real-PostgreSQL invariant queries in `crates/integration-tests/tests/payment_position_invariants.rs`; assert allocations, on/off-balance positions, ledger idempotency and provider observations, never entry count alone.
- [ ] T090 [US4] Add `crates/integration-tests/tests/payment_post_settlement_refund.rs` for full/partial refund after one/all weekly-month transfers and payout: no implicit reversal, linked exact recovery, truthful buyer refund and one approved receivable/loss break.
- [ ] T091 [US4] Add `crates/integration-tests/tests/payment_refund_dispute_races.rs` for pending-refund→dispute, dispute→refund, settled-refund→late-dispute, failed-refund→alternative replacement, dispute reversal→later refund, partial provisional dispute, principal-versus-fee debit and double principal debit; add `crates/integration-tests/tests/payment_alternative_refund.rs` for replay/lost-response, wrong/replayed beneficiary, destination swap, unauthorized duplicate and cross-rail clearing. Assert one active/settled buyer reimbursement and exact excess receivable/loss break; T002 adds the protected provider fixture/path before T018.

### Implementation for User Story 4

- [ ] T092 [US4] After OQ-PR-05, implement its approved transfer ownership/discharge mapping in `crates/plugin-host/src/payment_entries.rs`; mutation tests prove neither seller-owned nor approved controlled-position mode double-discharges at payout.
- [ ] T093 [US4] Implement source-allocated payout request/settled/failed/reversed status in `crates/plugin-host/src/payment_entries.rs`; seller-owned connected balance stays memorandum/off-balance and any approved controlled mode uses its own pending entries; concurrent batches cannot over-allocate.
- [ ] T094 [US4] Implement pre/post-settlement refund request/settled/failed allocation in `crates/plugin-host/src/payment_entries.rs`, reversing seller allocation + Ever Now fee and sourcing post-transfer/payout recovery only through verified reversal/authorized receivable/loss; customer lifecycle never reposts an already observed provider balance fact, and terminal card failure keeps alternative-refund-due without restoring earnings.
- [ ] T095 [US4] Update `docs/architecture/{ledger-and-money-path.md,payments-rail.md}` and `docs/money-path-defects.md` with requested/confirmed, OQ-PR-05 ownership, D3 transfer-vs-payout and post-settlement refund truth without deleting historical findings.
- [ ] T096 [US4] Migrate capture-lane direct capture/install-leader/outbid refund in `crates/plugins/auction/src/service.rs`; pending/failed refund remains visible and OQ-PR-02 break enforced.
- [ ] T097 [US4] Migrate settlement eligibility/D3 week-once/month-weekly transfer scheduling in `crates/plugins/auction/src/service.rs`; exact source allocations plus undisbursed balance reconcile and no year scaffolding is introduced.
- [ ] T098 [US4] Implement approved D3 transfer/payout-frequency scheduler and withdrawal status in `crates/plugins/wallet/src/payouts.rs`; versioned timing/frequency/minimum and OQ-PR-05 ownership remain truthful.
- [ ] T099 [US4] Add capture-level reimbursement-budget/allocation schema and locking in `crates/db/migrations/*payment_reimbursement_budget*.sql` and `crates/db/src/payment_allocations.rs`; card refund/dispute/chargeback/alternative-refund principal transitions through reserved/provisional/settled/released/reversed, failed-card→alternative replacement is atomic, active principal cannot exceed capture and provider principal/fee observations remain separate.
- [ ] T100 [US4] Add `alternative_refund` contract/operation/hosted-beneficiary binding and cross-rail accounting in `crates/contracts/payments/src/lib.rs`, `crates/worker/src/payments/apply_result.rs`, `crates/plugin-host/src/payment_entries.rs` and `crates/plugins/payments-fake/src/alternative_refunds.rs`; terminal card failure keeps buyer debt and seller/fee reversals while separately authorized exact replay settles once. T002 must add the exact approved live-adapter path here before T018; fake-only completion cannot launch.
- [ ] T101 [US4] Implement D32/D72/D3 fee and rounding policy in `crates/core/src/money.rs` and `crates/plugin-host/src/payment_entries.rs`; `crates/ledger/tests/payment_fee_rounding.rs` proves ceiling on buyer/seller commissions, Ever Now-absorbed ordinary costs and only elected seller-paid 1.5% Instant Payout, with floor/bankers/itemization mutations.

**Checkpoint**: US4 functional scope is independently evidenced; another story's green tests cannot
substitute for its declared journey.

## Phase 7: User Story 5 - Rail and merchant-entity changes never rewrite history (Priority: P1)

**Goal**: Bind historical operations to exact rail/entity/config versions and drain obligations before withdrawal.

**Independent Test**: Change defaults across previous-release fixtures and open cases; prove no reroute, fabrication, deletion or stranded drain surface.

### Tests for User Story 5

- [ ] T102 [US5] Add normalized previous-release fixture under `crates/integration-tests/fixtures/payment_previous_release/` and `crates/integration-tests/tests/payment_migration.rs` empty/rerun/rollback/read/restart tests; deleted/fabricated counts zero.

### Implementation for User Story 5

- [ ] T103 [US5] Add explicit simulated/unresolved reporting in `crates/cli/src/payment_legacy_report.rs`; provider-looking rows get no fabricated reference/state/entity.
- [ ] T104 [US5] Update `docs/architecture/payments-rail.md`, `docs/operations/payment-reconciliation.md`, `docs/self-host/payment-rails.md` and generated API examples; preserve old surfaces and label fake/ledger-only evidence.
- [ ] T105 [US5] Implement `enabled|disabled_for_new|draining|fully_disabled` lifecycle and open-obligation proof in `crates/plugins/payments-stripe/src/lib.rs`, `crates/db/src/payment_operations.rs` and `crates/api/tests/payment_plugin_surfaces.rs`; old refund/dispute/webhook/cursor completes during drain and full withdrawal is clean-install/zero-obligation only.

**Checkpoint**: US5 functional scope is independently evidenced; another story's green tests cannot
substitute for its declared journey.

## Phase 8: User Story 6 - Finance can operate breaks without inventing money facts (Priority: P2)

**Goal**: Expose bounded finance read/retry/compensation over append-only observations and breaks.

**Independent Test**: Exercise seeded breaks with unauthorized, stale, duplicate and force-success mutations while provider truth remains fixed.

### Tests for User Story 6

- [ ] T106 [US6] Add `crates/integration-tests/tests/payment_provider_observations.rs` for dispute/chargeback/payout-reversal/reserve/fee observation, freeze, linked authorized response and unrecoverable loss; missing authority leaves a break.

### Implementation for User Story 6

- [ ] T107 [US6] If OQ-PR-07 is approved, add finance routes from `crates/api/src/finance/payment_reconciliation.rs`; `crates/api/tests/finance_payment_reconciliation.rs` denies ordinary/support/wrong capability without existence leaks.
- [ ] T108 [US6] Implement audited retry/compensation in `crates/worker/src/payments/manual_action.rs`; original retry reuses key, compensation is a new linked operation with actor/rationale/two-person rule, and no force-success command exists.
- [ ] T109 [US6] Add bounded-label audit/metrics in `crates/worker/src/payments/telemetry.rs` and planted-secret/high-cardinality controls in `crates/worker/tests/payment_telemetry.rs`.

**Checkpoint**: US6 functional scope is independently evidenced; another story's green tests cannot
substitute for its declared journey.

## Phase 9: User Story 7 - An agent spends only inside its operator's mandate (Priority: P1)

**Goal**: Keep actor/operator/mandate/cap/approval/disclosure identity consistent across UI, REST, assistant and MCP.

**Independent Test**: Run concurrent-cap and approval/SCA handoff attacks plus the exact cross-transport agent journey.

### Prerequisite for User Story 7

- [ ] T110 [US7] Under D110 (Draft): before any agent-seller E2E, consume `docs/architecture/agent-genesis.md` and the "Agent genesis under D110" section of `specs/010-durable-payment-rail/spec.md` through GEN-T01–GEN-T12 below; spec 009 is in this tree (`specs/009-seller-activation/spec.md`), genesis mints an Operator key against the existing D93 activation checkout with caps typed by the paying browser or the signed-in console, identity/rank seller activation stays in 009, and no duplicate rail executor is built.

### Tests for User Story 7

- [ ] T111 [US7] Add `crates/integration-tests/tests/agent_payment_mandate.rs` for hosted SetupIntent/MIT re-read, within-cap rank/time, approval-required frozen quote, revocation/SCA, cross-key 32-way cap race, complete bid log and exact delivered operator-notification/audit cardinalities.
- [ ] T112 [US7] Add `apps/web/e2e/release/agent-commerce.spec.ts` for first-payout hosted onboarding/status with an operator-only action URL, and prove agent genesis there only by running GEN-T09's D110 journeys in `apps/web/e2e/checkout/agent-genesis.spec.ts` (filled limits redeem once paid; skipped limits wait for the console with the token intact; agent-supplied caps set nothing, with a red control; wrong-agent/replay/expiry refusal) through the REST and GEN-T08 MCP genesis doors; T110 is a prerequisite and no provider-only substitute may pass (re-pointed by D110).
- [ ] T113 [US7] Add one release-artifact operator-funded agent-buyer journey in `apps/web/e2e/release/agent-buyer-commerce.spec.ts`: MCP bid/buy → approval-required and forced-SCA operator-web handoff → authoritative provider re-read → exact bid/slot result → safe MCP result + delivered operator notification/full bid log; replay/wrong-operator/changed-quote/alternate-charge mutations must fail.

### Implementation for User Story 7

- [ ] T114 [US7] Implement delegated credential/mandate/cap/approval versioning in `crates/auth/src/api_keys.rs`, `crates/core/src/principal.rs` and `crates/plugins/risk/src/agent_spend.rs` with plugin-owned migrations; atomic reservations span every key of one accountable operator and an agent cannot widen policy.
- [ ] T115 [US7] Adapt every rank, time-operation and owner-safe payment status/resume action from `crates/api/src/actions/payment_operations.rs` through `crates/api/src/mcp/payments.rs`, `crates/plugins/assistant/src/payment_actions.rs` and `apps/web/src/actions/payments.ts`; a generated action-surface inventory and contract matrix prove equivalent idempotency/money/fees/slot/status/error plus D35/D50 disclosure version/source semantics and explicit audience exceptions, failing on any missing/divergent pair.
- [ ] T116 [US7] Implement complete durable bid-log plus operator-notification delivery receipts/retry/exhaustion in `crates/plugin-host/src/payment_outbox.rs` and `crates/worker/src/payments/operator_notifications.rs`; `crates/integration-tests/tests/agent_payment_notifications.rs` fails queued-only, missing-channel, duplicate-delivery and truncated-log controls.
- [ ] T117 [US7] Persist D35/D50 disclosure version/source in `crates/core/src/payment_operation.rs`, include it in canonical fingerprints in `crates/core/src/idempotency.rs`, and expose it through `crates/api/src/mcp/payments.rs`, `crates/plugins/assistant/src/payment_actions.rs` and `apps/web/src/actions/payments.ts`; contract/mutation tests fail missing, stale or divergent purchase copy.

### Agent genesis under D110 (Draft, awaiting approval)

These tasks implement the `GEN-FR-*` requirements in `spec.md` and are numbered apart so that T001–T134
keep their identities. The requirement-to-test table is `docs/architecture/agent-genesis.md` §10. A task
that names an `OQ-GEN-*` gate builds nothing of that gate's question until it is decided. Every
genesis route and page stays behind the deployment switch, off by default, and is not offered to payers
until OQ-GEN-01, OQ-GEN-02, OQ-GEN-03, OQ-GEN-05 and OQ-GEN-07 are ruled, GEN-T12 is built, and the spec
is approved. GEN-T03 and GEN-T05 may be built to green but are held unmerged until OQ-GEN-02 is ruled:
once prepare accepts limits, a prepare given one limit or an invalid pair either refuses before the rail
or goes ahead without caps, and each of those is one of the two open options, so no build of that code
is neutral. No claim expires until OQ-GEN-03 is ruled, so T112's expiry refusal is written only after that
ruling, together with GEN-T01's expiry test.

- [ ] GEN-T01 [genesis-claim-schema-and-domain] Add a core migration `crates/db/migrations/<timestamp>_agent_genesis_claim.sql` (registered in `CORE_MIGRATIONS`; hashes only; caps all-or-none; a state CHECK over open, bound, awaiting_caps, ready, redeemed, declined, with no `expired` state; no DELETE) and `crates/auth/src/genesis.rs` (mint, bind, attach checkout, mark paid only from `bound`, console caps through `KeyCaps::validate`, decline, status, and redeem under `FOR UPDATE` with `issue_api_key` in the same transaction; no expiry), proven with controls in `crates/auth/tests/genesis.rs`: `only_hashes_are_stored`, `handoff_is_single_use`, `both_writers_refuse_what_keycaps_validate_refuses`, `half_pair_is_never_stored_and_issues_no_key`, `redeem_before_caps_is_refused_and_the_token_survives`, `concurrent_redeems_mint_exactly_one_key`, `mark_paid_after_redeem_changes_nothing` (its red control runs the transition without its state guard and must show the claim back at `ready` and a second key minted); the `expired` state and `unredeemed_claim_expires_under_the_ruled_window` are written only after OQ-GEN-03 is ruled (GEN-FR-02, GEN-FR-03, GEN-FR-07, GEN-FR-10, GEN-FR-11, GEN-FR-12, GEN-FR-21).
- [ ] GEN-T02 [genesis-routes-and-console-api] Add `crates/api/src/genesis.rs` (credential-free create, status, bind and redeem under `deny_unknown_fields`; session-only `/v1/my/genesis` list, caps and decline through `refuse_key` then `DeferredJson`), the off-by-default deployment switch, the `/v1/genesis` pointer in `checkout_required`'s `402`, and the API bundle, proven by `crates/api/tests/genesis_routes.rs` (`create_without_caps_is_201`, `create_with_cap_fields_is_422_and_writes_nothing`, `create_is_rate_limited_per_origin`, `each_secret_is_refused_in_another_secrets_place`, `claim_bearer_is_401_with_a_redeem_hint`, `redeem_and_status_refuse_cap_fields`, `redeemed_key_carries_the_typed_caps`, `redeemed_key_cannot_recap_itself`, `status_names_no_account_and_foreign_claims_are_404`), `crates/api/tests/genesis_console.rs` (`key_on_console_caps_route_is_403_before_body`, `session_with_malformed_caps_is_422`, `foreign_claim_is_404`, `decline_closes_the_claim_and_the_token_is_dead`) and `crates/api/tests/checkout_required.rs` (`genesis_key_still_gets_402_on_direct_lanes`) (GEN-FR-01, GEN-FR-02, GEN-FR-04, GEN-FR-09, GEN-FR-10, GEN-FR-15, GEN-FR-16, GEN-FR-17).
- [ ] GEN-T03 [genesis-checkout-browser-caps, held unmerged until OQ-GEN-02 is ruled] In `crates/checkout/src/prepare.rs` and `crates/checkout/src/booking.rs`, attach a bound claim to an activation checkout only (the binding read only from `x-ever-now-genesis`), freeze its caps per checkout, and mark it paid in the booking's savepoint after `mark_activated`, leaving the claim `bound` when prepare refuses before the rail or the booking refuses after payment; in `crates/checkout/src/sessions.rs`, make the hosted fallback refuse a checkout with a genesis claim attached with `409` before any rail call, and build no fallback limit behaviour (OQ-GEN-01); what prepare does with a half-filled or invalid pair is OQ-GEN-02, which is why this task is held unmerged; prove it in `crates/integration-tests/tests/agent_genesis.rs` (`bound_checkout_with_caps_is_accepted`, `unbound_checkout_with_caps_is_refused`, `a_lying_notification_books_nothing`, `caps_come_from_the_checkout_that_was_paid`, `typed_caps_make_the_claim_redeemable_once_paid`, `skipped_caps_activate_the_account_and_issue_no_key`, `replays_after_redeem_leave_one_key_and_the_claim_redeemed`, `genesis_rides_activation_only`, `genesis_ledger_legs_equal_plain_activation`, `existing_address_signed_out_is_409_before_the_rail_and_the_claim_stays_bound`, `activated_operator_signed_in_is_409_before_the_rail_and_the_claim_stays_bound`, `activation_race_refunds_in_full_and_leaves_the_claim_bound`) and `crates/api/tests/checkout_token.rs` (`hosted_fallback_refuses_a_genesis_checkout_before_the_rail`, `hosted_fallback_still_serves_a_plain_activation`, `cap_query_parameters_on_checkout_routes_change_nothing`, `non_genesis_fingerprint_is_unchanged`), then run `ever-now-admin verify-ledger` on the test database (GEN-FR-04, GEN-FR-05, GEN-FR-08, GEN-FR-09, GEN-FR-10, GEN-FR-12, GEN-FR-13, GEN-FR-14).
- [ ] GEN-T04 [genesis-checkout-browser-caps, after deploy] Live on dev in Stripe TEST mode: a plain activation (the flow `apps/web/e2e/checkout/claim-and-activation.spec.ts` drives locally) still books with unchanged ledger legs, and with the switch on for dev a skipped-path genesis activation reaches `awaiting_caps` with no key; record the deployed commit, the checkout id and the ledger check in the PR (GEN-FR-25).
- [ ] GEN-T05 [genesis-checkout-page-and-browser-binding, held unmerged until OQ-GEN-02 is ruled] Add `apps/web/src/routes/activate/agent.tsx`, `apps/web/src/routes/activate/agent-bind.ts` and `apps/web/genesis-binding.mjs` (with its Dockerfile COPY and `tools/check-image-modules.mjs` entry) under the payment CSP as a runtime-free route, proven by `apps/web/src/checkout-view.test.ts` ("limit inputs carry no value attribute and refuse autofill", "a view that reads limits from the URL is caught", "the agent's label renders as quoted data under the fixed warning") and `apps/web/src/genesis-binding.test.ts` ("a cross-site request forwards no binding header", "a client-supplied binding header is dropped") (GEN-FR-03, GEN-FR-05, GEN-FR-06, GEN-FR-19).
- [ ] GEN-T06 [developers-console-genesis-ui] In `apps/web/src/routes/dashboard/index.tsx`, Developers lists the account's paid claims awaiting limits with empty inputs, set-caps and decline, proven by `apps/web/e2e/developers-genesis.spec.ts` ("inputs render empty; blank submit errors; typed limits ready the claim; redeem then lists the key", with the empty state as control) (GEN-FR-17).
- [ ] GEN-T07 [genesis-operator-notice-mail] Queue the operator notice on redeem from `crates/auth/src/genesis.rs` through `crates/checkout/src/notifications.rs`, proven by `crates/auth/tests/genesis.rs` (`redeem_queues_exactly_one_notice_without_the_raw_key`, `failed_redeem_queues_nothing`) (GEN-FR-18).
- [ ] GEN-T08 [genesis-mcp-tools] Add `start_genesis`, `genesis_status` and `redeem_claim` to `crates/api/src/mcp.rs` as calls of the REST handlers, proven by `crates/api/tests/mcp.rs` (`genesis_tools_equal_rest_and_carry_no_limit_fields`), and warn on `/docs/mcp` that the raw key lands in the agent's transcript (GEN-FR-20).
- [ ] GEN-T09 [genesis-both-path-e2e] Add `apps/web/e2e/checkout/agent-genesis.spec.ts` with zero skips in the Stripe TEST lane: "typed limits on the Payment Element redeem once", "empty limits, then the console, then redeem", "cap values on the link's query string and fragment set nothing" (with its red control), "opening the link consumes nothing", "a second browser is told not to pay", "the return page never readies a claim"; "the hosted fallback converges on the same claim" is written only after OQ-GEN-01 is ruled (GEN-FR-03, GEN-FR-05, GEN-FR-08, GEN-FR-09, GEN-FR-10, GEN-FR-23).
- [ ] GEN-T10 [D64, blocked on OQ-GEN-07] Put the live-update design of `docs/architecture/agent-genesis.md` §8 up for a decision; once one option is approved, build it and prove it in `apps/web/e2e/checkout/agent-genesis.spec.ts` ("after payment the page reaches its state without a reload, and says when it last checked") and `apps/web/e2e/developers-genesis.spec.ts` ("a claim paid elsewhere appears on refocus"), each with a control (GEN-FR-22).
- [ ] GEN-T11 [genesis-docs-and-status, after deploy] Bring `docs/product/agents-on-ever-now.md`, `docs/architecture/checkout-and-webhooks.md`, the roadmap and the `crates/api/src/mcp.rs` module note to what the deployed commit proves, including every sentence D110 "What this overtakes" names and GEN-FR-15's statement that a genesis key cannot buy yet.
- [ ] GEN-T12 [blocked on OQ-GEN-05] Build the D98 §2 ceiling once, in the validation both writers call in `crates/auth/src/keys.rs`, proven by `crates/auth/tests/genesis.rs` (`ceiling_binds_both_writers`) (GEN-FR-24).

**Checkpoint**: US7 functional scope is independently evidenced; another story's green tests cannot
substitute for its declared journey.

## Phase 10: User Story 8 - A self-hoster can prove the rail without accidental live money (Priority: P1)

**Goal**: Boot money-disabled, opt into explicit simulation and prove all six MVP presets without fake/live fallback.

**Independent Test**: Run clean compose disabled/demo/invalid-live modes and six-preset/D74/restart/year/per-minute controls.

### Tests for User Story 8

- [ ] T118 [US8] Add D74 release E2E in `apps/web/e2e/release/payment-cancellation-refusal-reclaim.spec.ts` plus real-PostgreSQL races in `crates/integration-tests/tests/payment_cancellation_races.rs`; before/at/after-start, early transfer/payout, no-runner-up and full-new-quote mutations are mandatory.
- [ ] T119 [US8] Add six-preset proof in `crates/integration-tests/tests/payment_slot_presets.rs` and `apps/web/e2e/release/payment-time-presets.spec.ts`, including below-15-minute and below-$5-USD refusal, mid-period no-show, all scheduled tranche cardinalities and a static known-dirty scan that fails if 010 introduces year schema/route/provider scaffolding.

### Implementation for User Story 8

- [ ] T120 [US8] Complete `docker-compose.yml`, `Dockerfile.api`, `Dockerfile.web` and `docs/self-host/payment-rails.md`; clean compose app+PostgreSQL boots money-disabled, explicit demo completes simulated rank/time/restart recovery, and incomplete live mode fails readiness/actions without fallback.
- [ ] T121 [US8] Implement D74 database-time pre-start cancellation, seller refusal/no-show full-charge refund/no-runner-up and full-price rank reclaim in `crates/plugins/auction/src/service.rs` and `crates/plugins/ranks/src/service.rs`; cancel↔transfer/payout follows approved OQ-PR-14 recovery without gating buyer reimbursement.
- [ ] T122 [US8] Implement the six MVP preset shapes in `crates/plugins/auction/src/service.rs` and `crates/worker/src/payments/tranches.rs`: 15m/30m fixed whole-period capture-once, guarded hour/day holds, week one transfer and month weekly tranches with exact undisbursed refund; add no year path under D15/D19/D53 and no per-minute money while OQ-PR-15 is open.
- [ ] T123 [US8] Correct additive product documentation in `docs/product/auction-mechanics.md`, `docs/architecture/payments-rail.md` and the roadmap to the six MVP presets, week/month tranche rules, D74 cancellation/refusal/reclaim and explicit D15/D19/D53 year deferral; preserve historical notes and mark superseded claims rather than deleting them.

**Checkpoint**: US8 functional scope is independently evidenced; another story's green tests cannot
substitute for its declared journey.

## Phase 11: Cross-story release and evidence gates

**Purpose**: Exercise integrations that intentionally span multiple user stories and produce the
immutable browser/provider/performance/privacy/CI/trace evidence required for `VERIFIED DONE`.

- [ ] T124 Add `apps/web/e2e/release/payment-rail.spec.ts` for auth-required rank, six MVP time presets, hold/outbid/release, capture/refund, buy-now/transfer/payout, missing return/notification and compensation-pending with zero Playwright retries.
- [ ] T125 Add human-seller release E2E in `apps/web/e2e/release/seller-onboarding-payout.spec.ts`: authenticated hosted payee onboarding → provider re-read/standing → first payout pending/settled/failed reconciliation from exact eligible sources, with planted bank/identity/provider-id leakage controls and no provider-only substitute.
- [ ] T126 Validate `specs/010-durable-payment-rail/contracts/openapi.yaml` and test closed RFC 7807, actor/operator scope, `no-store` on every private success/shared error, canonical plugin raw route and rate/body limits in `crates/api/tests/payment_contract.rs`; Redocly zero-error.
- [ ] T127 Add protected actual-executor Stripe lane `crates/integration-tests/tests/stripe_payment_rail.rs` for real 3DS/SCA hosted action + re-read, SetupIntent/MIT mandate, payee onboarding/standing, authorize/capture/release/refund, signed notification/re-read/reconciliation and Connect transfer/payout status; also execute the exact OQ-PR-02-selected live bank-push adapter/hosted-beneficiary journey recorded by T002. Any missing credential or sub-journey yields required `not_run`/aggregate failure.
- [ ] T128 Add D24-corpus restart/outage/rate-limit/backlog characterization in `crates/integration-tests/tests/payment_reconciliation_soak.rs`; retain observed capacity knee/cadence without inventing launch threshold.
- [ ] T129 Run D24 corpus/cadence load/restart via `tools/perf/payment-rail.mjs`; retain samples/hardware/tools/config/observed knee in `artifacts/payment-rail/performance.json` without invented threshold.
- [ ] T130 Emit path invariants to `artifacts/payment-rail/invariants.json`: provider object/position, ledger/allocation/end balances, orthogonal states and exact operation/attempt/job/outbox/audit counts plus mutations.
- [ ] T131 Add allowlist snapshots in `crates/integration-tests/tests/payment_privacy.rs` across HTML/JSON/problem/SSE/log/metrics/trace/evidence; only exact operator no-store response may contain an action URL.
- [ ] T132 Extend `specs/008-mvp-verification-gates/contracts/feature-evidence.schema.json` and 010 trace with FR/SC ids, migration hashes, provider mode, orthogonal states/cardinalities/SHA/digest/reconciliation reports.
- [ ] T133 Add fail-closed dependencies/mutations in `.github/workflows/ci.yml` and `tools/verify-mvp-evidence.mjs` for DB/crash/browser/provider/reconciliation/privacy/migration lanes, including skip/cancel/timeout/missing/pending.
- [ ] T134 Produce `artifacts/payment-rail/requirements-trace.json` and update the roadmap only to attained E-level; unresolved OQs/fake-only/missing deployed adoption keep `VERIFIED DONE` false.

**Checkpoint**: T124–T134 are terminal at one exact release artifact; partial, skipped or provider-
substitute evidence cannot upgrade any functional story to released/verified status.

## Dependencies and parallel ownership

```text
T001–T018 approval/freeze
  └─> T019–T061 immutable RED + shared foundation
        ├─> T062–T073 US1
        └─> T074–T076 US2
T074–T076 US2 ─> T077–T087 US3
T077–T087 US3 ─> T088–T101 US4 and T106–T109 US6
T077–T101 reconciliation/refund surfaces ─> T102–T105 US5 drain/history
Spec 009 + T062–T101 ─> T110–T117 US7
T062–T101 ─> T118–T123 US8
T062–T123 all story closures ─> T124–T134 cross-story release/evidence
```

Key component edges:

```text
T026–T038 operation/schema/contracts + T039–T046 ledger/DB/effect/stores
  └─> T054–T061 executor/fake rail
T047–T053 middleware/plugin/config/entity/mode/provider positions
  └─> T069 Stripe adapter; T074 hosted action; T078, T081–T084 notification/reconciliation
T039–T046 + T079, T080, T085–T087 provider reconciliation
  └─> T088–T101 transfer/payout/refund/reimbursement work
T044, T045 break/observation stores + T077–T087 reconciliation
  └─> T106–T109 finance operations
T062–T101 domain/payment slices
  └─> T110 Draft 009 adoption ─> T111–T117 operator-funded agent actions
T110 D110 re-point ─> GEN-T01 claim domain ─> GEN-T02 routes, GEN-T03 checkout caps
  GEN-T03 ─> GEN-T04 live dev check, GEN-T07 notice
  GEN-T02 ─> GEN-T06 console, GEN-T08 MCP; GEN-T02 + GEN-T03 ─> GEN-T05 page
  GEN-T05 + GEN-T06 + GEN-T07 ─> GEN-T09 both-path E2E ─> GEN-T11 docs
  OQ-GEN-07 ─> GEN-T10 live updates; OQ-GEN-05 ─> GEN-T12 ceiling
  OQ-GEN-02 ─> merge of GEN-T03 and GEN-T05; OQ-GEN-03 ─> GEN-T01 expiry and T112's expiry refusal
  OQ-GEN-01 + OQ-GEN-02 + OQ-GEN-03 + OQ-GEN-05 (GEN-T12) + OQ-GEN-07 ─> offered to payers
T062–T123 all story closures
  └─> T124–T134 whole-release/provider/browser/performance/evidence gates
```

Parallel ownership is allowed only for disjoint files. Contract, operation state, ledger mapping,
worker executor and migrations each have one writer at a time. Dirty
BUILD money/idempotency paths remain untouched until landed/reviewed.

## Completion rule

All 134 tasks must be completed or explicitly made non-applicable by an approved spec amendment.
The D110 genesis scope additionally requires GEN-T01–GEN-T12; a GEN task blocked on an open
`OQ-GEN-*` gate cannot be closed by building a default for that gate.
No fake, internal-ledger, local-only, skipped-provider or generic-green-CI result can close a real
payment requirement. The feature is `VERIFIED DONE` only at the evidence level actually attained
under Draft 008, and `RELEASED` additionally requires exact deployed-artifact adoption.

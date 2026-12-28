# Traceability: Durable payment-rail execution and reconciliation

No mapping below marks work complete. It defines which tasks/evidence must prove each requirement on
the exact implementation SHA/artifact. Fake provider evidence remains simulated.

## Functional requirements

| Requirement | Primary implementation tasks | Required proof |
|---|---|---|
| FR-001 | T029, T054, T064 | DB/network boundary + crash matrix |
| FR-002 | T029, T032, T056 | rollback/exact cardinality |
| FR-003 | T027, T062, T117 | golden fingerprint + every-field/disclosure mutation |
| FR-004 | T027, T035, T062, T063 | exact replay/conflict/32-way race |
| FR-005 | T035, T054, T064 | stable same-key lost-response proof |
| FR-006 | T030, T049, T050 | cross-rail/entity/config-change controls |
| FR-007 | T026, T032, T056, T077 | transition property + out-of-order control |
| FR-008 | T032, T054, T058, T063 | expired/slow lease + two-worker race |
| FR-009 | T036, T054, T069 | contract/outcome matrix |
| FR-010 | T055, T057, T128 | poison/backoff/exhaustion/recovery soak |
| FR-011 | T056, T089 | one result transaction + rollback control |
| FR-012 | T075, T076 | forged return/missing return browser proof |
| FR-013 | T037, T061, T075, T131 | owner/expiry/no-store/privacy snapshots |
| FR-014 | T081, T078 | exact raw-body signature negative matrix |
| FR-015 | T081, T078 | receipt-before-ack + duplicate cardinality |
| FR-016 | T082, T084 | event hint versus inspected object mutation |
| FR-017 | T038, T083, T085 | cursor/restart/missing-event convergence |
| FR-018 | T038, T083, T086 | per-position snapshots + zero blend control |
| FR-019 | T056, T082, T086 | immutable mismatch → one break |
| FR-020 | T040, T041, T089 | zero early external ledger facts |
| FR-021 | T039–T041, T088, T089, T092–T094 | full position/account property suite |
| FR-022 | T092, T089 | transfer reclassification/end balances |
| FR-023 | T094, T089, T096, T100, T053 | pending/settled/failed/alternative refund + provider-position matrix |
| FR-024 | T093, T089, T098 | payout reserve/settle/fail/reverse |
| FR-025 | T040, T041, T071 | verified reference/amount and release-capture race |
| FR-026 | T025, T036–T038, T050 | provider-neutral guard + cross-reference refusal |
| FR-027 | T037, T038, T074, T083 | action/standing/inspect/events/balances contracts |
| FR-028 | T034, T098 | no buyer float + provider-backed wallet projection |
| FR-029 | T033, T109, T131 | audit allowlist + planted-secret controls |
| FR-030 | T075, T107, T076, T126, T047 | every private success/error no-store + closed RFC 7807 contract |
| FR-031 | T107, T108, T106 | capability/rationale/no-force-success controls |
| FR-032 | T059–T064, T068, T077 | complete fake seam + simulated label control |
| FR-033 | T069, T074, T081–T083, T127 | actual executor/webhook/reconcile Stripe lane |
| FR-034 | T029–T031, T103, T102 | additive upgrade/no fabricated facts |
| FR-035 | T025, T036–T038, T040, T104 | versioned adapters + old surface tests |
| FR-036 | T109, T128, T129 | bounded metrics/backlog/capacity report |
| FR-037 | T055, T128 | versioned config boundary tests |
| FR-038 | T070, T071, T096–T098 | one operation service across all money consumers |
| FR-039 | T108, T106 | immutable original + linked compensation |
| FR-040 | T024, T079, T127, T129–T134 | exact feature evidence/fail-closed aggregate |
| FR-041 | T056, T046 | exactly-one safe transition outbox facts |
| FR-042 | T082, T044, T106 | dispute freeze/re-read/reversal/loss accounting |
| FR-043 | T071 | capture failure leaves sale unsold/no runner-up |
| FR-044 | T049, T052 | fail-closed live config/no fake fallback |
| FR-045 | T056, T042, T043 | one DB target/transaction + startup/role refusal |
| FR-046 | T094, T097, T106, T090 | refund/transfer allocation + reversal/failure controls |
| FR-047 | T049, T081, T048, T105 | plugin capabilities/registration/migration/drain/full-disable proof |
| FR-048 | T075, T070, T071, T076, T096–T098, T110, T124, T115, T112, T117 | one UI/REST/assistant/MCP action + disclosure parity matrix |
| FR-049 | T111, T112, T114, T115, T116 | dual principal + mandate/cap/approval/race/delivered-notification proof |
| FR-050 | T052, T120 | plain money-disabled + explicit demo + fail-closed live self-host |
| FR-051 | T049, T081–T083, T078, T080 | protected pre-binding locator + exact match/orphan controls |
| FR-052 | T026, T034, T037, T074, T111, T112 | non-money setup/onboarding + authoritative binding |
| FR-053 | T049, T081, T078, T080 | keyed/payload digest/config version + conflict/orphan break |
| FR-054 | T038, T055, T069, T084, T080 | recovery horizon + inspect-or-break/no fresh create |
| FR-055 | T029, T030, T041, T088, T089, T090 | many-to-many exact allocation/cumulative constraints |
| FR-056 | T039–T041, T088, T089, T092–T095, T106, T090 | eligibility/post-settle refund/provider positions/fees/loss |
| FR-057 | T082, T106, T045 | provider observation provenance + once-only application |
| FR-058 | T026, T056, T076, T130, T065 | orthogonal provider/application state + safe projection |
| FR-059 | T030, T038, T040, T069, T071, T127, T072, T067 | provider-authoritative hold deadline + DB-time/inspection/close boundary proof |
| FR-060 | T027, T029, T030, T032, T062, T063, T070, T071, T028, T066 | server-derived effect generation + distinct-key race/next-generation proof |
| FR-061 | T094, T100, T091 | failed-card-refund debt + linked idempotent bank-push proof |
| FR-062 | T041, T106, T099, T091 | reversible shared capture budget + principal/fee split + double-principal-debit break |
| FR-063 | T083, T086, T053 | authoritative provider balance transaction/position proof |
| FR-064 | T096, T097, T014, T121, T118 | D74 cancel/refusal/no-show/no-runner-up + early-transfer race |
| FR-065 | T070, T066, T121, T118 | full-price reclaim + new generation race |
| FR-066 | T001, T088, T101 | ordinary versus Instant Payout fee + ceiling mutation matrix |
| FR-067 | T097, T122, T119, T123 | hour/day/week/month lanes + undisbursed refund + no-year control |
| FR-068 | T071, T072, T067, T073 | D36 configured-lead cap/concrete disclosure + independent close+guard deadline races |
| FR-069 | T046, T111, T116 | complete bid log + delivered-notification receipt/failure |
| FR-070 | T003, T049, T050, T051 | per-entity approval/disclosure/`EVER NOW` descriptor inspection |
| FR-071 | T050, T048, T105 | disabled-for-new/drain/zero-obligation full withdrawal |
| FR-072 | T081, T126, T087 | canonical route + acknowledgement/lifecycle type distinction |
| FR-073 | T027, T115, T117 | frozen D35/D50 disclosure fingerprint + four-adapter parity |
| FR-074 | T029–T032, T056, T042, T043 | exact env targets + one pool/transaction + least-privilege role |
| FR-075 | T096, T124, T122, T119 | 15m/30m capture-once/minimum/refund proof |
| FR-076 | T122, T119, T123, T015 | whole-period copy/amount + no per-minute/unused-remainder claim |
| FR-077 | T111, T112, T114, T115, T116, T117, T113 | MCP→operator approval/SCA→provider→slot→notice/log one-identity E2E |
| FR-078 | T074, T098, T053, T051, T125 | human seller hosted onboarding/standing/first-payout browser E2E |

## Success criteria

| Criterion | Tasks/evidence |
|---|---|
| SC-001 | T062–T064; exact operation/provider/domain/ledger/job/outbox/audit report |
| SC-002 | T058, T064; subprocess crash-boundary matrix |
| SC-003 | T054–T061; complete fake outcome matrix and mutation controls |
| SC-004 | T077, T050, T075, T078, T081–T086; duplicate/order/drop/drift reconciliation proof |
| SC-005 | T039–T041, T088, T089, T092–T094, T070, T071, T096–T098, T130; end-balance/provider-position proof |
| SC-006 | T078, T109, T131; planted-secret/privacy snapshots |
| SC-007 | T079, T127, T130; protected real Stripe exact-artifact evidence |
| SC-008 | T029–T031, T102–T104; empty/previous/rerun reports |
| SC-009 | T132–T134; Draft 008 trace and fail-closed aggregate mutations |
| SC-010 | T049, T081, T048; plugin surface/capability/disable matrix |
| SC-011 | T114, T111; 32-way multi-key cap + exact audit/notification |
| SC-012 | T115, T112; UI/REST/MCP/assistant contract divergence mutation |
| SC-013 | T052, T120; clean self-host money-disabled/demo/live-failure proof |
| SC-014 | T074, T114, T111, T112; mandate/approval/genesis/onboarding dual-principal journeys |
| SC-015 | T039–T041, T088, T089, T092–T094, T106, T090; post-settlement $105 allocation/position mutation matrix |
| SC-016 | T075, T078, T081–T083, T080; pre-binding/raw-gone/conflict/orphan/horizon convergence |
| SC-017 | T082, T106, T045; provider-initiated observation exact application/response |
| SC-018 | T056, T076, T130, T065; provider-success/domain-inadmissible/compensation proof |
| SC-019 | T071, T127, T072, T067; fake + protected Stripe capture-before/expiry/close-race mutation |
| SC-020 | T028, T066; 32 distinct-key one-effect race + incompatible conflict + valid next generation |
| SC-021 | T094, T100, T091; failed card refund + exact authorized bank-push replay/lost-response proof |
| SC-022 | T099, T053, T091; three refund/dispute orderings + pending positions + provider double debit |
| SC-023 | T014, T121, T118; D74 cancel/refusal/reclaim and early-transfer race browser/DB proof |
| SC-024 | T122, T119, T123; six MVP presets, tranche cardinalities, undisbursed refunds, zero year scaffolding |
| SC-025 | T072, T067, T073; over-cap lead/missing disclosure + insufficient close+guard/no-late-capture mutations |
| SC-026 | T111, T116; complete bid log + delivery receipt/failure, queued-only mutation |
| SC-027 | T088, T051, T101; ceiling/fee/descriptor worked examples + known-bad mutations |
| SC-028 | T048, T105; old obligations drain and dirty full withdrawal fails; clean install withdraws |
| SC-029 | T126, T047, T087; all private no-store, closed Problem, canonical acknowledgement/receipt types |
| SC-030 | T042, T043, T117; four-adapter disclosure + exact DB target/role controls |
| SC-031 | T122, T119; 15m/30m capture-once, below-minimum refusal and wrong-lane mutations |
| SC-032 | T119, T123, T015; whole-period UI/API/evidence + planted metered/unused-credit claim |
| SC-033 | T111, T112, T114, T115, T116, T117, T113; release agent-buyer cross-transport one-operation journey |
| SC-034 | T074, T098, T053, T051, T125; release seller onboarding/first-payout browser journey |

## Owner, analysis and approval gates

| Gate | Tasks | Required evidence |
|---|---|---|
| OQ-PR-01 | T001 | approved versioned D3 thresholds/guards/frequencies/fees/minimums |
| OQ-PR-02 | T002 | selected bank-push rail/provider/corridor, hosted beneficiary, authority/recovery/SLA and exact adapter/evidence path |
| OQ-PR-03 | T003 | approved entity/corridor/currency/tax/holding/tranche/late+alternative-refund provider boundary |
| OQ-PR-04 | T004 | raw-notification retention/encryption/deletion policy |
| OQ-PR-05 | T005 | approved legal ownership and worked accounting entries |
| OQ-PR-06 | T006 | protected-provider cadence and required/not-run policy |
| OQ-PR-07 | T007 | finance capability and two-person authority |
| OQ-PR-08 | T008 | retained legacy-history classification evidence |
| OQ-PR-09 | T009 | hosted/SCA reservation + inadmissible-success compensation ruling |
| OQ-PR-10 (resolved) | T010 | D25/D35 full-charge refund citation |
| OQ-PR-11 | T011 | guest/staff live-money boundary |
| OQ-PR-12 | T012 | delegated cap/reservation/refund/approval semantics |
| OQ-PR-13 | T013 | post-settlement recovery/clawback/loss authority |
| OQ-PR-14 | T014 | D3 Tier-2 pre-start transfer versus D74 free-cancellation recovery authority |
| OQ-PR-15 | T015 | D53 per-minute MVP versus `[SOON]` contradiction and exact money semantics |
| Preapproval analysis | T016, T017 | Executable trace/mutation gate, Spec Kit analysis and Redocly lint green |
| Final approval/freeze | T018 | approval only after T001–T017; any normative edit reopens T016–T018 |

## Exact-base RED control mapping

| Task | Requirement/control it must fail before implementation |
|---|---|
| T019 | FR-001/FR-020/FR-038; final-looking external fact with zero rail calls |
| T020 | FR-021–FR-024; transfer+payout double discharge and refund without asset reduction |
| T021 | FR-010; permanent/unknown poison retry |
| T022 | FR-014–FR-017; missing signed route, provider inspection and missed-event cursor |
| T023 | FR-018; equal/opposite position drift hidden by blended comparison |
| T024 | FR-040; exact SHA/DB/failure/mutation provenance for every RED control |

## User story journey mapping

| Story | Positive journey | Required negative/control journey |
|---|---|---|
| US1 | create → execute/recover → one verified domain+ledger result; inspected hold admitted only when deadline covers close+guard → capture before deadline | rollback, exact conflict, distinct-key same-effect race, valid next generation, insufficient admission window, expiry/close race, decline/permanent, ambiguous, two-worker/32-way/lost response |
| US2 | owner action → hosted provider → return/re-read → result | forged success, wrong owner/entity/rail, expiry, abandoned browser, secret/cache leak |
| US3 | signed receipt → acknowledgement → inspect → apply, plus pull/balance convergence | invalid raw signature, route/type drift, duplicate/order/drop, cursor rollback, equal/opposite drift, cached/leaky private response |
| US4 | capture/settle/transfer/payout, human-seller hosted onboarding/first payout, pending→settled/failed→bank-push refund and refund/dispute budget | provider-only onboarding substitute, bank/identity leak, early posting, double discharge/reimbursement/debit, status-implied asset, unauthorized fallback, reversal/failure, wrong fee/rounding |
| US5 | historical rail/entity survives default/account migration and drains after disable | cross-rail ref, missing credentials, reroute-on-retry, dirty full withdrawal, legacy fabricated fact |
| US6 | authorized no-store break inspect/retry/compensation | ordinary/wrong capability, force success, arbitrary ref/ledger post, missing rationale, open Problem extensions |
| US7 | MCP agent-buyer → operator approval/SCA web handoff → provider re-read → exact rank/time result → delivered notice/full bid log, plus genesis/onboarding + disclosure parity | cross-transport quote/operation swap, queued-only notice, truncated log, agent widens authority, actor=legal buyer collapse, cross-key overspend, forged/wrong/expired action/token, adapter/disclosure divergence |
| US8 | plain self-host money-disabled; explicit demo six whole-period presets + D74 cancel/refusal/reclaim/restart; opt-in live | implicit fake, below-minimum money call, per-minute/unused-remainder claim while OQ-PR-15 open, year scaffolding, wrong tranche/reclaim/cancel timing, whole-app boot refusal, missing live config accepted, dirty provider full-disable |

## Authority and dependency mapping

| Area | Authority / owner | 010 boundary |
|---|---|---|
| Lane/winner/rank economics | Specs 003/006 + D1/D15/D19/D25/D32/D50/D53/D55/D74 + OQ-PR-15 | Domain supplies frozen continuation/request; 010 executes six whole-period MVP presets, D74 outcomes and full-price reclaim. Later decisions supersede any year-MVP statement; per-minute money stays open. |
| Seller activation/kind | Draft 009 | 009 consumes verified rank provider result; it does not duplicate webhook/reconcile/executor. |
| Authentication/guest linking | Spec 007 + R3/R7/OQ-PR-11 | 010 requires accountable principal; identity migration remains external. |
| D3 transfer/frequency/accounting | D3/D32/D55 + OQ-PR-01/OQ-PR-05/OQ-PR-14 | Transfer timing is seller trust; payout frequency is orthogonal; ordinary costs are Ever Now expense; Instant Payout is seller-paid 1.5%; connected ownership and cancel-race recovery await approval. |
| Refund/no-show policy | D1/D25/D35/D74 + OQ-PR-02/OQ-PR-13/OQ-PR-14 | Full buyer charge and bank-push fallback are ruled; 010 awaits authority/details for execution and post-settlement/early-transfer recovery. |
| Agent-funded commerce | D4 + OQ-PR-12 | Operator is legal/funding buyer; risk gate owns cap/approval; 010 proves delivered notice/full bid log; no agent-native rail. |
| One action/four adapters | D8.3 + D35/D50 | UI/REST/assistant/MCP share actions and binding disclosure version/source; provider/staff/operator-console exceptions are explicit. |
| Plugin ownership | D21/D70 | Provider routes/jobs/schedules/migrations register through payment plugins; core imports no provider. |
| Self-host | Constitution VIII | App + PostgreSQL boots money-disabled; demo explicit; live mode adds provider config, not a service. |
| Staff/admin authority | D14/D26 + R6/OQ-PR-07 | Read-only reports may precede approved mutations; no session-equals-admin default. |
| Tax/legal/invoices | OQ-PR-03 and separate legal/finance work | Store immutable inputs/entity; not a tax engine. |
| Notifications delivery | D4/D13 / notification feature | Shared channel owns transport, but 010 cannot close agent buying without a delivered receipt/failure and full bid log. |
| Provider plurality/crypto | D1/D30 P2/P4 + OQ-PR-03 | Contract neutral; no second live rail unless Stripe lacks a required MVP holding capability, which triggers a separately specified licensed fallback. Crypto remains out. |
| Evidence/release | Draft 008 | All 010 evidence uses exact SHA/artifact and fail-closed aggregation. |
| Authorization expiry | Provider-authoritative object + D36 lead/disclosure ruling | Persist inspected `capture_before`; admission independently requires close+guard coverage; seller lead is capped at one purchasable slot and concrete start/end are frozen without treating lead as part of the hold. |

### Functional-requirement authority ranges

This is an authority mapping by coherent requirement range, not a claim that each individual row has
an independent decision citation. Proposed engineering mechanics remain subordinate to the named law.

| FR range | Primary authority |
|---|---|
| FR-001–FR-020 | D23/D30, Constitution VIII, provider-confirmed-fact safety |
| FR-021–FR-025 | D1/D3/D25/D32/D72 + OQ-PR-05/OQ-PR-13 |
| FR-026–FR-040 | D2/D8.3/D14/D21/D23/D30/D66–D68 + Draft 008 |
| FR-041–FR-046 | D13/D25/D35/D72 + OQ-PR-07/OQ-PR-13 |
| FR-047–FR-054 | Constitution VIII, D4/D8.3/D21/D30/D66/D70 |
| FR-055–FR-063 | D1/D3/D25/D32/D72 + OQ-PR-02/OQ-PR-05/OQ-PR-13 |
| FR-064–FR-068 | D1/D3/D15/D19/D25/D36/D50/D53/D55/D74 + OQ-PR-14 |
| FR-069–FR-073 | D4/D13/D35/D50/D66 + D8.3 |
| FR-074–FR-078 | D68 + D4/D8.3/D50/D53/D15/D19 + OQ-PR-15 |

## Negative controls that must remain discoverable

1. final-looking ledger movement with zero rail calls;
2. Transfer + Payout seller double discharge;
3. RefundSettled without provider asset reduction;
4. permanent/unknown poison retry;
5. same caller key with each canonical field changed;
6. lost response with a deliberately changed retry key;
7. event JSON applied without provider inspection;
8. duplicate/out-of-order notification moving state backwards;
9. equal/opposite position drift hidden by a blended total;
10. forged browser success and action URL leakage;
11. missing live config silently selecting fake;
12. separate domain/ledger DB targets starting successfully;
13. skipped real-provider test returning green;
14. unresolved legacy row fabricated as provider success;
15. finance user without capability or rationale mutating a break;
16. charge refund being treated as if related seller transfers reversed automatically;
17. connected seller balance assumed to be an Ever Now asset/liability without OQ-PR-05 approval;
18. actor agent collapsed into legal/funding operator or concurrent keys each receiving the full cap;
19. hosted operator action URL returned to an agent credential;
20. same provider event id with a different payload digest accepted as duplicate;
21. pre-binding/orphan notification discarding the only retrievable locator;
22. a fresh create call after the adapter's safe idempotency/retrieval horizon;
23. provider success hidden or relabelled failure because the domain continuation became inadmissible;
24. post-settlement full refund failing to reverse exact seller allocation + Ever Now fee;
25. provider-initiated reversal/dispute/fee fabricated as an authenticated operation;
26. plain self-host silently selecting fake or failing all non-money app readiness;
27. UI, REST, assistant and MCP returning divergent money/slot/error/idempotency semantics;
28. dirty provider/entity disable withdrawing the historical notification/inspection/reconciliation needed by an open obligation, or clean full-disable leaving a surface registered;
29. 32 distinct caller keys creating multiple operations/provider calls for one server-derived domain generation, or a uniqueness guard blocking the next legitimate generation;
30. fixed authorization duration/job time permitting capture at/after the provider `capture_before` or after provider cancel/release.
31. failed card refund restoring seller/fee earnings or closing the buyer debt without a verified alternative bank-push settlement;
32. refund and dispute/chargeback reimbursing one capture twice, or hiding a provider double debit;
33. pending-refund customer status being used to infer provider available/pending/reserved balances;
34. free pre-start cancellation refused/charged, accepted at/after start, or made contingent on seller recovery;
35. seller refusal/no-show creating a runner-up or rank reclaim charging a delta;
36. floor/bankers commission rounding, ordinary provider cost itemization or non-elected Instant Payout fee;
37. a hold admitted when `capture_before` cannot cover close plus guard;
38. D4 notification only queued/not delivered, complete bid log absent or purchase disclosure missing/divergent;
39. provider entity silently using a non-`EVER NOW` descriptor or unapproved holding/tranche capability;
40. private 200/202/shared error without no-store or RFC 7807 accepting arbitrary provider/internal/PII properties;
41. HTTP acknowledgement and persisted notification processing lifecycle sharing the same ambiguous type;
42. unequal database targets starting, direct application-role ledger writes succeeding or env seam names drifting;
43. below-15-minute money call, sub-hour block using a hold/tranche, wrong week/month tranche cadence, or any newly introduced year scaffolding.
44. D36 configured lead above the purchasable slot, missing frozen concrete start/end, or a test that incorrectly treats seller lead/working availability as the authorization horizon.
44. per-minute monetary settlement or unused-remainder credit claimed while OQ-PR-15 remains open.
45. operator-funded agent-buyer path proven only as fragments, or approval/SCA transport swaps quote/operation/actor before result;
46. human seller onboarding/first payout proven only at provider/contract level or leaking bank/identity data.

Each control must fail for the intended defect on the exact test fixture. Removing, weakening,
skipping or replacing it with a generic count invalidates the mapped requirement evidence.

# Requirements-quality checklist: Durable payment-rail execution and reconciliation

**Purpose**: Review whether the Draft is complete, unambiguous, testable and safe enough to hand
to an implementation agent. A checked content item means the requirement is specified clearly; it
does not mean the behavior exists or has passed verification.

**Feature**: [spec.md](../spec.md)

## Authority and launch boundary

- [x] CHK001 The decision log through D74 is the named authority; coherent FR authority ranges, Constitution VIII and external dependencies are mapped in `traceability.md`, while engineering recommendations are explicitly subordinate rather than overclaimed as per-requirement rulings.
- [x] CHK002 Provider simulation, provider test mode and real marketplace money are three distinct evidence classes.
- [x] CHK003 No Draft, internal ledger row, browser return, webhook receipt or HTTP success alone authorizes a real-money claim.
- [x] CHK004 Live enablement fails closed when entity, currency, secret, webhook, capability or provider-mode configuration is incomplete.
- [ ] CHK005 A ruling records the remaining exact D3 transfer/payout tiers, guard times, frequencies and non-USD minimums while preserving D55's ruled $5 USD floor and the Instant Payout/ordinary-cost split (OQ-PR-01).
- [ ] CHK006 A ruling records selected bank-push provider/rail/corridor, hosted beneficiary verification, consent, two-person/retry/SLA details and exact implementation/evidence path for the ruled terminal card-refund fallback (OQ-PR-02).
- [ ] CHK007 Owner and provider approve the launch entity, corridor, currency, tax, holding/segregation, week/month-tranche, late-refund and alternative-refund-provider boundary (OQ-PR-03).
- [ ] CHK008 A ruling records signed raw-notification retention, encryption and deletion policy (OQ-PR-04).
- [ ] CHK009 Accounting approves or replaces the position-aware transfer, payout and refund mappings (OQ-PR-05).
- [ ] CHK010 A ruling records the protected real-provider test cadence and required/not-run policy (OQ-PR-06).
- [ ] CHK011 Approve finance capabilities and two-person compensation authority (OQ-PR-07).
- [ ] CHK012 Existing provider-looking history is proven simulated, externally reconciled or unresolved (OQ-PR-08).
- [ ] CHK013 A ruling resolves pending hosted/SCA reservation and inadmissible-success compensation (OQ-PR-09).
- [x] CHK014 D25/D35 resolve OQ-PR-10: an upheld seller refusal/no-show/non-delivery returns the full buyer charge including Ever Now's fee.
- [ ] CHK015 A ruling resolves the guest/staff real-money boundary (OQ-PR-11).
- [ ] CHK016 A ruling resolves exact delegated-agent cap reservation/period/refund/approval semantics (OQ-PR-12).
- [ ] CHK017 Product, accounting and legal resolve post-settlement seller allocation/clawback/loss authority (OQ-PR-13).

## Operation and crash semantics

- [x] CHK018 One immutable operation and dispatchable continuation commit before every provider call.
- [x] CHK019 Canonical request identity separates actor agent from accountable/legal/funding operator and includes delegation, mandate, cap, approval, source and continuation versions.
- [x] CHK020 Exact replay, one-field conflict, cross-rail/entity replay, same-key races and distinct-key/same-domain-effect races are explicit and measurable.
- [x] CHK021 Provider idempotency identity remains stable across process death, lease expiry and retry.
- [x] CHK022 No database transaction or aggregate lock spans provider network I/O.
- [x] CHK023 Result application re-locks and revalidates immutable operation and domain inputs in one transaction.
- [x] CHK024 Action-required, pending, retryable, ambiguous, declined, permanent and break-required states are not conflated.
- [x] CHK025 Terminal state cannot regress and an exact repeated fact returns the stored result without new effects.
- [x] CHK026 Every crash boundary has exact operation, attempt, provider, domain, ledger, job, audit and outbox cardinalities.

## Provider truth and reconciliation

- [x] CHK027 Browser/query values and unverified notification bodies are explicitly non-authoritative.
- [x] CHK028 Notification signatures use exact raw bytes, entity-scoped secret selection and negative controls.
- [x] CHK029 A verified notification durably stores keyed/payload digests, secret-config version and a protected retrievable locator before acknowledgement, then queues object inspection.
- [x] CHK030 Object inspection compares immutable owner, source, amount, currency, rail and entity before applying a result.
- [x] CHK031 Operation, event/object and balance reconciliation are separately defined with durable leases/cursors.
- [x] CHK032 Event cursor and page receipts commit together; duplicate, missing and out-of-order deliveries converge.
- [x] CHK033 Balance comparison is per position; equal-and-opposite differences cannot disappear through netting.
- [x] CHK034 Poison work becomes terminal or an explicit break under bounded policy; force-success is forbidden.
- [x] CHK035 Dispute/chargeback observations freeze affected future transfer/payout and create linked compensation or loss evidence.

## Accounting and domain integration

- [x] CHK036 Requested external movement never posts a final-looking external ledger fact.
- [x] CHK037 Capture, settle, transfer, payout request/settle/fail and refund request/settle/fail/alternative-bank-push entries are mapped separately.
- [x] CHK038 Transfer and payout are separate facts; OQ-PR-05 explicitly decides connected-balance legal ownership/discharge, and every allowed model prevents double discharge.
- [x] CHK039 Refund settlement follows authoritative provider balance transactions; related seller transfers reverse only through linked confirmed operations, failed card refund keeps buyer debt plus seller/fee reversals, and failed recovery never falsifies buyer truth.
- [x] CHK040 Cumulative child movements cannot exceed the verified source amount and every entry balances in one currency.
- [x] CHK041 Hold-lane, capture-lane, rank, transfer/tranche and payout consumers all use one operation service.
- [x] CHK042 A terminal capture failure leaves the sale unsold and does not cascade to a runner-up.
- [x] CHK043 Provider success with an inadmissible domain continuation becomes a break plus a new compensation, never erased truth.

## API, privacy and compatibility

- [x] CHK044 Public domain APIs create operations through closed application services; no free-form money-movement API exists.
- [x] CHK045 Every private owner/finance success and shared error is no-store; status/resume authorize actor/operator separately, return only rail-neutral safe fields and expose hosted action URL only to the operator.
- [x] CHK046 Finance mutation routes are conditional on OQ-PR-07, capability-gated, rationale-audited and never reveal hidden resources.
- [x] CHK047 Card, bank, identity-document, client-secret and credential values are absent from Ever Now schema/log/evidence contracts.
- [x] CHK048 Provider identifiers and statuses stay behind the adapter/protected evidence boundary.
- [x] CHK049 Provider-specific storage stays plugin-owned while operations, reconciliation and breaks stay core-owned.
- [x] CHK050 Migration is additive, preserves current surfaces/history and never fabricates provider facts.
- [x] CHK051 Legacy compatibility remains gated and tested for an approved interval; this Draft authorizes no deletion.
- [x] CHK052 Exact `DATABASE_URL`/`LEDGER_DATABASE_URL` canonical equality, one pool/transaction and a least-privilege ledger-owned schema/role own operation, continuation, ledger, audit and outbox atomicity; unequal targets refuse before work.

## Verification and traceability

- [x] CHK053 Every normative requirement and success criterion has a stable identifier.
- [x] CHK054 Every FR and SC maps to implementation tasks and positive/negative evidence.
- [x] CHK055 Every user story has an explicit **Independent Test**, an independently useful positive journey, a refusal/recovery control and a story-closure task set after shared foundations.
- [x] CHK056 Deterministic fake, real PostgreSQL, subprocess crash, raw HTTP, browser and real-provider lanes are distinguished.
- [x] CHK057 Real-provider proof exercises the actual executor, result transaction and reconciliation path at an exact SHA.
- [x] CHK058 Required evidence includes exact DB/schema/provider mode, artifacts, counts, known-bad controls and mutation ability.
- [x] CHK059 Empty, previous-release, rerun, restart and rollback/read-compatibility migration fixtures are required.
- [x] CHK060 Scale/soak uses D24's 100k+ seeded every-record-kind corpus, realistic hot distribution and configurable closes/payment/retry/notification cadence; launch thresholds come from measured characterization, not an invented number.
- [ ] CHK061 Reviewer reruns Spec Kit analysis, OpenAPI lint, executable trace/sequence coverage and known-bad-control discovery with no uncovered item.
- [ ] CHK062 Approve the post-analysis resolved specification and compatibility interval only after CHK005–CHK013, CHK015–CHK017, CHK061, CHK076 and CHK077 are complete and the final trace validator is rerun; any later normative correction requires reanalysis, revalidation and reapproval.

## MVP cross-surface completeness

- [x] CHK063 Owning provider plugins, shared contracts, core primitives, declared capabilities, route/job/schedule registration, migrations and obligation-aware disable/drain/full-withdraw behavior are explicit.
- [x] CHK064 One closed action layer serves UI, REST, assistant and MCP with reviewed provider/staff/operator-console exceptions.
- [x] CHK065 SetupIntent/MIT and payee onboarding are durable non-money operations; agent actor and legal/funding operator are not collapsed.
- [x] CHK066 D4 mandate, cap, approval, exact replay, cross-key race, delivered notification, complete bid log, disclosure, revocation and agent seller/payout journeys are specified.
- [x] CHK067 Plain self-host boots app + PostgreSQL with money disabled; explicit demo is simulated; live mode is opt-in and fail-closed.
- [x] CHK068 Pre-binding notification recovery retains a protected locator, detects event-id/digest conflict/orphans and stops creation past the safe retry horizon.
- [x] CHK069 Many-to-many allocations, shared capture reimbursement budget, alternative refund, seller eligibility, post-settlement $105 refund, provider fees/reserves/adjustments and provider observations are modeled.
- [x] CHK070 Outbox/SSE/WS operation status uses safe rail-neutral facts and cannot expose provider/action secrets.
- [x] CHK071 Provider outcome and domain application/compensation are orthogonal; provider success after a stale quote remains visible and creates one break/compensation intent.
- [x] CHK072 A delayed-capture hold persists provider-authoritative `capture_before`; D36 separately caps configured lead at one purchasable slot and requires concrete start/end disclosure, while admission requires close+guard coverage and database-time/provider re-read prevent capture at/after expiry or cancel/release.
- [x] CHK073 Server-derived effect type/subject/generation uniqueness protects single-shot domain work across distinct caller keys without blocking a ruled later bid/reclaim generation.
- [x] CHK074 Protected real-provider proof includes real 3DS/SCA, SetupIntent/MIT, payee onboarding/standing, hold expiry and every required money/reconciliation sub-journey; partial skip cannot pass.
- [x] CHK075 The executable trace validator is specified to fail on duplicate/gapped FR/SC/OQ/US definitions, missing/orphan trace/tasks/checklist/index rows, route/operation/type drift, nonexistent/ranged task references or any task absent from the trace.
- [ ] CHK076 Product and accounting resolve D3 Tier-2 pre-start transfer versus D74 free-cancellation recovery (OQ-PR-14).
- [ ] CHK077 A ruling resolves D53's per-minute MVP versus `[SOON]` contradiction and exact unused-remainder/refund semantics (OQ-PR-15).
- [x] CHK078 Terminal card-refund failure restores only provider-proven asset, keeps alternative-refund-due and seller/fee reversal, and closes through a linked authorized idempotent bank-push operation with hosted verified beneficiary, cross-rail clearing and protected selected-provider evidence.
- [x] CHK079 Card refunds, disputes, chargebacks and alternative refunds share one reversible reserved/provisional/settled/released/reversed capture budget; principal and fee observations stay separate, and double principal debit remains two facts plus one receivable/loss break, never two buyer credits.
- [x] CHK080 Pending customer refund/payout status is separate from authoritative available/pending-outbound/reserved provider balance positions; early-debit and settlement-debit fixtures each post their provider fact once, and `rail:platform` is non-posting.
- [x] CHK081 D74 free pre-start cancellation, at/after-start refusal, seller refusal/no-show full refund/no runner-up and full-new-price rank reclaim include boundary and transfer/payout races.
- [x] CHK082 The six MVP presets are 15m/30m/hour/day/week/month; below-15-minute/below-$5-USD blocks and below-$5 initial USD rank claims refuse before money, week transfers once, month weekly, undisbursed tranches refund, and D15/D19/D53 forbid year scaffolding in 010.
- [x] CHK083 While OQ-PR-15 is open, 15m/30m are labeled fixed whole-period prepaid and no usage timer changes money or invents unused-remainder credit.
- [x] CHK084 D32 ordinary gateway/standard payout/refund costs are Ever Now expense, elective Instant Payout alone is seller-paid 1.5%, and D72 ceiling rounding has floor/bankers mutations.
- [x] CHK085 Per-entity launch configuration binds provider approval/capability evidence, marketplace disclosure and inspected `EVER NOW` statement descriptor.
- [x] CHK086 Historical provider/entity obligations retain credential resolution, notification, inspection and reconciliation during drain; full withdrawal requires zero-open-obligation proof.
- [x] CHK087 RFC 7807 is a closed safe schema and every private 200/202/shared 401/404/409/429/503 response is no-store with planted provider/internal/PII controls.
- [x] CHK088 HTTP `NotificationAcknowledgement.disposition` and persisted receipt `processing_status` are distinct, and every artifact uses `{platform_entity}`.
- [x] CHK089 D35/D50 quality/no-warranty disclosure version/source is fingerprinted and returned equivalently by UI, REST, assistant and MCP.
- [x] CHK090 Cross-spec/product-doc corrections are additive: later decisions supersede year-MVP and old tranche statements, while 009 integration is explicitly conditional on that branch being adopted.
- [x] CHK091 One operator-funded agent-buyer E2E crosses MCP request, operator-web approval/SCA, provider re-read, exact bid/slot result, delivered notification and full log without changing identity/quote/operation.
- [x] CHK092 One human-seller browser E2E crosses hosted onboarding, authoritative standing and first payout pending/settled/failed reconciliation without bank/identity data entering Ever Now.

## Review gate

This checklist intentionally remains open. No live-provider enablement, payout scheduler, finance
mutation UI or `VERIFIED DONE` claim may proceed while CHK005–CHK013, CHK015–CHK017, CHK061,
CHK062, CHK076 or CHK077 is unchecked. CHK014 is checked because D25/D35 already decide the buyer
refund amount.

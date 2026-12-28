# Implementation plan — Feature 019

## Constraints

- Extend the existing API/worker/plugin/outbox architecture; do not add a notification, moderation,
  analytics or staff microservice.
- Feature 019 projects and orchestrates; owner features remain the only writers of money, fulfilment,
  profile, tag, rank and identity state.
- All migrations are additive and plugin-owned under D70's ordered runner. Applied migrations are immutable.
- Admin is a separate origin/application/router/build graph. Public app assets never import it.
- D82 capability grants/admission remain Feature 011-owned. This package contains no staff role/boolean.
- Provider/model/storage network calls never run while holding database transactions or target locks.
- Missing policy, reciprocal contract or protected evidence fails launch closed.

## Architecture

```text
owner domain transaction
  -> source fact + ever_now_outbox event (same transaction)
       -> Feature 004 realtime consumer marker
       -> Feature 019 catalogue router -> logical intent (unique key)
             -> render artifact -> provider attempt -> Novu -> Resend/push
             <- authenticated delivery/bounce/complaint observation
       -> Feature 020 webhook consumer marker

owner submission version -> moderation screen (AI plugin)
  pass -> one-use typed authorization -> owner compare-and-set publish
  fail/unsure -> moderation case -> capability-scoped admin review -> typed owner remedy

source sale/refusal/report facts -> risk observations -> versioned decision
  -> separately admitted remedy (when ruled)
  -> append-only integrity adjustment -> public projection correction watermark

source product facts + definition registry + corrections
  -> bounded analytics projections -> existing public serializers/counters
```

## Phase A — Policy and reciprocal-contract gates

1. Validate current D10/D13/D14/D26/D57/D74/D76/D78/D82 decision set and record unresolved approval gates.
2. Generate exact source-event/audience/action/scope ownership registries from Features 003/004/006/007/
   009/010/011/015/017/018/020.
3. Require reciprocal drift tests: source events, action ids, scope semantics, owner versions and money/
   fulfilment states may not be copied by hand.
4. Release a machine-readable N1–N25 catalogue with all entries represented and policy-blocked fields explicit.
5. Release moderation/remedy, risk-signal/decision and analytics-definition registries.

Exit: all identifiers have one owner; unresolved policy appears as machine-readable blockers, not defaults.

## Phase B — Persistence and migration compatibility

1. Add `p_integrity` plugin-owned catalogue, intent, attempt, observation, moderation, case, evidence, risk,
   adjustment and analytics tables.
2. Add immutable release tables/digests and hardened transition functions.
3. Map existing `p_notify.done` and `mail_outbox` rows to an explicit legacy compatibility state without
   fabricating provider delivery.
4. Add indexes for logical-key uniqueness, DB-time eligibility, leases, queue ordering, source/correction
   watermarks and stable account/case cursors.
5. Prove migration retry/upgrade from current main and plugin disabled/enabled startup.

Exit: migration catalogue, constraints, roles and compatibility tests pass on real PostgreSQL.

## Phase C — Catalogue router and logical intents

1. Replace hard-coded event matching with generated catalogue/source-version dispatch.
2. Resolve audiences through current canonical owner adapters and record subject references, not raw provider
   addresses, in logical keys.
3. Insert one intent under a unique canonical tuple; source replay returns the existing id/state.
4. Render exhaustive typed templates from source snapshots and owner-state copy dictionaries.
5. Preserve existing transactional “event handled plus local intent exists” semantics while removing the
   claim that local creation equals end-to-end delivery.

Exit: duplicate/reordered/concurrent source storms yield the exact expected intent set and no provider calls.

## Phase D — Provider dispatch and reconciliation

1. Implement the notifier contract and Novu adapter with stable idempotency, exact request/response limits,
   redaction and typed outcomes.
2. Dispatch with short DB claims and no open transaction during network I/O.
3. Persist append-only attempts; update intent only after compare-and-set reacquisition.
4. Authenticate/dedupe Novu/Resend observations and reduce accepted/delivered/bounced/complained states.
5. Implement ambiguity reconciliation before resend, bounded retry, DLQ diagnosis and authorized replay.
6. Expose account/staff delivery projections and Feature 017 preference commands.

Exit: fake-provider fault matrix and protected Novu+Resend synthetic-recipient lane pass.

## Phase E — Moderation contracts and AI screen

1. Implement immutable submission/version/content normalization and owner action correlation.
2. Implement moderation contract plus fixed-config OpenRouter adapter with strict structured output.
3. Persist policy/model/prompt/schema/provider versions and response evidence digest.
4. Convert every invalid/provider failure to `unsure`; issue publish authorization only for valid pass.
5. Consume authorization through owner compare-and-set publish adapters with reciprocal drift tests.
6. Open held cases for fail/unsure with deterministic priority/deadline and private coarse user status.

Exit: clean/fail/unsure/malformed/timeout/stale-version mutation suites prove no fail-open route.

## Phase F — Reports, evidence and cases

1. Add bounded report admission with subject version freeze, category registry and abuse controls.
2. Aggregate related reports into cases without deleting reporter facts.
3. Add evidence upload quarantine, type/size validation, malware scan and encrypted opaque storage reference.
4. Add capability-audited short-lived evidence viewing; prohibit reusable storage URLs and inline unscanned
   content.
5. Implement compare-and-set assignment leases, queue order and typed decision/remedy adapters.
6. Implement Feature 015 appeal/evidence projections and hard assertion that decisions do not move money.

Exit: case races, cross-capability/cross-tenant leakage, malware and D78 no-money controls pass.

## Phase G — Admin isolation and capability scopes

1. Correct the stale admin placeholder and build `apps/admin` only for `now-admin.ever.co`.
2. Consume Feature 007 current staff-account session posture and Feature 011 current scope grants; remove/
   migrate the stale role-like `Principal::Staff` path under its owning contract.
3. Add separate admin router, cookie, CORS, CSP, CSRF, robots/noindex/cache and deployment configuration.
4. Generate queue/navigation/field/action visibility from semantic capabilities.
5. Route every mutation through Feature 011 action admission and current grant-version revalidation.
6. Implement grant administration only through the non-implied capability with self-escalation controls.

Exit: build-graph, cross-origin, revocation-race and full cross-capability matrices pass.

## Phase H — Integrity credit and refusal risk

1. Ingest versioned linkage/refusal/sale/feedback facts as observations.
2. Implement D57 deterministic linkage classes and D10 distinct-fingerprint/one-buyer-cap calculations.
3. Emit append-only credit exclusions/restorations without touching source money/fees/fulfilment.
4. Apply correction overlays to current and frozen-archive public serializers with watermarks.
5. Implement D78 refusal rate as exact numerator/denominator/window projection; while threshold is unset,
   expose only authorized observe state and install no automatic suspension action.
6. Route any future ruled remedy through a versioned decision plus separate Feature 011 action.

Exit: linked/wash/cap/appeal/archive/refusal property and no-money mutation suites pass.

## Phase I — Analytics dictionary and honest counters

1. Release definitions for every public/internal counter/event with source and correction semantics.
2. Classify bot/test/seed/staff/Ever Now-operated/insider activity fail-closed.
3. Build bounded source-fact consumers and exact-integer projections with source/correction watermarks.
4. Adapt current `/stats`, `/about`, board/profile/archive/OG serializers to read owned projections or
   reproducibly compute from source facts; Feature 019 does not serialize their domain objects.
5. Implement correction/invalidation events and visible stale/unavailable states.
6. Add high-cardinality/metrics-label/privacy budget checks and cookieless first-party browser proof.

Exit: exact recomputation and synthetic/insider mutation controls pass every protected counter.

## Phase J — Scale, browser, operations and launch evidence

1. Seed deterministic 100k-each intents, attempts, cases, reports, risk observations and analytics facts,
   including hot keys, long tails, duplicate/reorder storms and poison items.
2. Capture query plans, worker throughput/fairness, API latency/memory and browser/admin performance against
   explicit budgets; tiny real tables are rejected.
3. Run normal and launch-auth Playwright manifests for user delivery, report, staff moderation/evidence,
   risk/credit reason, counter correction, mobile and accessibility.
4. Run protected Novu+Resend delivery/bounce evidence and moderation provider pass/fail/unsure evidence.
5. Validate exact-SHA evidence manifests, reciprocal registry digests, schemas, runbooks and terminal CI.

Exit: missing/skipped/pending provider/browser/performance evidence fails; all approval gates are either ruled
and encoded or launch remains blocked.

## Failure and retry classification

| Stage | Retry? | Ambiguity | Recovery |
|---|---|---|---|
| Source fact/outbox transaction | transaction retry only | none after commit visibility | owner idempotency |
| Catalogue intent creation | transaction retry | none, unique logical key | replay source event |
| Render | bounded deterministic retry | none | fix catalogue/template, same intent |
| Provider dispatch | bounded | timeout-after-accept | reconcile stable provider idempotency key first |
| Provider observation | transaction retry | duplicate/reorder | unique provider event plus monotonic reducer |
| AI screen | bounded | timeout/malformed = unsure | held case; never fail-open |
| Evidence storage/scan | bounded | upload may be incomplete | quarantine; content digest adoption only |
| Staff mutation | request retry via Feature 011 | external owner command classification | same action fingerprint/idempotency |
| Projection/correction | bounded rebuild | partial batch | source/correction watermark resume |

## Migration and compatibility

- Existing notify behavior remains enabled until the catalogue router proves equivalent N4/N5 intent
  creation. Dual-read is permitted; dual-write to provider delivery is not.
- `p_notify.done` rows become `legacy_local_fanout_completed` evidence only. They do not backfill delivered.
- Current `mail_outbox` data may be adopted only when its exact source event/audience can be proven; unknown
  provenance stays explicit and is never dispatched as new mail.
- The stale staff principal/placeholder is migrated through Feature 007/011-owned contracts. Feature 019
  never silently maps `Staff` to all capabilities.
- Public counter cutover is per definition, with dual-compute comparison and visible watermark before read
  authority changes.

## Security and privacy

- Secrets stay in deployment secret stores; artifacts contain only redacted ids/digests/lengths.
- Evidence is encrypted, quarantined and capability-audited. Retention remains blocked, not guessed.
- Admin/public cookie and origin boundaries are mechanically tested.
- Public report/status endpoints use canonicalization, admission budgets, neutral errors and no case oracle.
- Template/model/provider payloads are bounded; user content is never interpreted as a tool/action/scope.
- Metrics labels prohibit account/e-mail/case/evidence/provider identifiers.

## Observability

Record bounded metrics for source lag, intent state/age, dispatch/reconcile/DLQ counts, provider outcome,
moderation hold/queue age, overdue cases, evidence quarantine/scan, scope denials/revocations, risk observe/
decision counts, integrity adjustments, projection lag and counter correction age. Logs use opaque ids and
reason classes only. Alerts name a runbook and never page from user-controlled cardinality.

## Rollback and disable controls

- Catalogue entries/channels can be disabled prospectively without deleting intents/attempts.
- Provider adapter can pause dispatch while source intent creation continues.
- Moderation provider failure remains held; there is no bypass switch that publishes.
- Admin remedy classes can be disabled independently by action registry without granting fallback authority.
- Integrity/analytics projection versions can roll read authority back to the previous verified definition;
  corrections remain appended.
- Plugin disable never drops schema/data. Re-enable resumes from durable source/correction watermarks.

## Definition of done

Implementation is not done because code exists, local tests pass, a provider accepted a request, or an AI
returned pass. Done requires exact candidate SHA, complete reciprocal registries, all policy decisions,
real protected provider evidence, deterministic 100k-each scale evidence, complete browser manifests,
terminal CI and rollback/runbook proof.

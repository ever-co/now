# Implementation plan — Feature 017

## Constraints

- Work in the existing API/web/worker/plugins; do not add a dashboard service or truth store.
- Preserve the three-environment promotion model and package/image ownership.
- Additive migrations only. No legacy removal.
- Feature dependencies remain authoritative; reciprocal schemas and generated registries must drift-fail.
- No live money or production enablement follows merely from implementing this package.

## Architecture

```text
browser /dashboard
  -> Solid server-only loaders/actions
  -> existing private API boundary
       -> Feature 007 current principal (no reauthentication interface yet)
       -> Feature 011 complete action/capability registry
       -> Feature 012 legal applicability/receipt/retention
       -> owner reads: 009 / 010 / 015 / 018 / 019
       -> bounded versioned composition (no shadow writer)
  <- private/no-store projection + source watermarks

outbox account-scoped event -> private SSE invalidation -> canonical refetch

export/closure request -> existing worker durable operation
  -> owner-specific idempotent stages -> evidence journal
```

## Phase A — Decisions and reciprocal contracts

1. Record GATE-017-01..08 and consume D77 exactly: Connect Express is the sole outward-money rail;
   the facilitated implementation stays built but permanently refuses outward calls.
2. Pin exact HEAD/path/SHA-256/publication state for Features 007/009/010/011/012/015/018/019. Dirty,
   untracked or changed owner contracts make implementation readiness false.
3. Import Feature 007's actual principal/recovery contract. Because it publishes no reauthentication,
   keep export/closure/authority widening blocked rather than inventing a carrier or proof.
4. Import the complete Feature 011 authority projection and complete exact Feature 010
   `PaymentOperation`, including orthogonal provider, application and continuation truth. Withdrawal stays blocked until Feature 010
   publishes reciprocal admission.
5. Import Feature 012 legal applicability/publication/receipt/retention and Feature 015
   fulfilment/refund/appeal states. Appeal evidence remains blocked until Feature 015 republishes a
   free-text plus URL shape, which may also carry Feature 027 upload ids (D109); Feature 017 adds no file
   machinery.
6. Compose Feature 018 exact profile operations and D88 retired-handle projection, and Feature 019 exact
   preference operation/taxonomy. Import Feature 011's committed distinct audited staff action/capability;
   do not define a local release action or activate it before Feature 007's port/reauthentication lands.
7. Generate a reciprocal contract matrix; absent/renamed owner state or action fails CI.

Exit: every projected field and command has one owner, version, state mapping and unavailable behavior.

## Phase B — Data and query foundations

1. Add only lifecycle operation/evidence tables that Feature 017 owns: export, closure, effect journal.
2. Add account-scoped stable pagination indexes to owner stores only through their owning migrations.
3. Prove current account/handle/agent relationships and cross-account isolation at the database boundary.
4. Implement version/watermark reads without locking hot marketplace writers.
5. Benchmark at 100k-each before accepting query shapes.

Exit: strict schema and query-plan tests pass; no unbounded collection or provider call exists in reads.

## Phase C — Versioned projections

1. Extend `GET /v1/my/overview` with the v1 envelope, attention sources and bounded summaries.
2. Version `GET /v1/my/wallet` with independent money dimensions and withdrawal capability.
3. Add bounded sales, purchases, positions, activity, settings and operator cursors only where the
   overview summary cannot honestly fit.
4. Add closure preflight and export/closure operation status reads.
5. Generate OpenAPI/router/type fixtures and negative privacy cases.

Exit: API contract tests prove all states, headers, scopes, cursors, version conflicts and redaction.

## Phase D — Commands

1. Route every command through Feature 011 admission and its exact owner operation; retain the generic
   settings endpoint only as a permanent 410 zero-mutation tombstone.
2. Implement compare-and-set settings plus field-level conflict diff and exact controlled-seller target.
3. Implement withdrawal only after the Feature 010 reciprocal contract lands, then only through Connect
   Express behind ruled corridor capability; keep the facilitated adapter selectable for proof but
   permanently refusing before outward dispatch.
4. Implement operator credential/cap/approval/kill controls only after Feature 007/011 reauthentication
   admission is reciprocal. Account suspension never grants D88 handle-release authority.
5. Implement idempotent export and closure orchestration with Feature 012 legal context and per-effect
   evidence only after their approval gates close.
6. Compose D87 appeal evidence as free text plus URL-as-given/time/unverified only; no upload route/store.
   Feature 027 file ids are accepted by value (D109); Feature 017 still owns no upload route or store.
7. Compose D88 reason-free 410/sitemap removal and separately gated staff release; prove no auto-release
   and zero identity/history inheritance on reissue.

Exit: race/crash/retry/ambiguous-response suites show one logical effect and honest intermediate state.

## Phase E — Browser surface

1. Split private navigation into overview, profile, tags, sales, purchases, wallet and settings routes or
   stable tabs while retaining one canonical location scheme and noindex behavior.
2. Render deterministic attention, exact as-of/degradation, tuple-based money copy and field capabilities.
3. Render export/closure/operator workflows as unavailable while reauthentication is unpublished; once
   reciprocal, use only the owner interface and explicit consequences.
4. Preserve no-JS login handoff, but require hydration for dashboard actions and visible client failure.
5. Complete responsive, keyboard, screen-reader, focus, zoom and touch behavior.

Exit: the reviewed browser manifest passes in normal and launch-auth postures.

## Phase F — Operations and launch evidence

1. Add reconciliation, export/closure backlog, stale projection, provider ambiguity and credential-revoke
   metrics with privacy-safe cardinality.
2. Add DLQ/manual-recovery runbooks for every external cleanup or delivery effect.
3. Run the exact named ten-relation 100k corpus, seven plans/measurements and GATE-017-08 budgets; no
   measurement may claim pass before the budget decision is pinned.
4. Run protected real-provider payout/KYC tests per enabled Connect Express corridor and pair the
   known-good control with a real-call-path facilitated-rail permanent-refusal test.
5. Require terminal exact-SHA CI, dependency-pin validation, strict evidence validation and surgical
   one-pointer mutation controls for decisions, corpus, browser, CI, provider and performance claims.

Exit: launch evidence names exact SHA, policies, corpus, provider posture and rollback/disable switches.

## Migration and compatibility

- Add versioned fields/responses before requiring them.
- Dual-read compatibility may exist temporarily; there is never more than one writer for a fact.
- Backfill only typed derivable lifecycle metadata. Unknown legacy authority/payment/retention state remains
  explicit and blocks unsafe operations.
- A rollback disables new commands/routes and returns to the prior projection reader; it never deletes
  operation/evidence history or reverses a provider effect by database rollback.

## Risks

| Risk | Control |
|---|---|
| stale UI moves money | capability version + canonical pre-command revalidation |
| optimistic copy | complete tuple-to-copy table with negative mutation tests |
| cross-account leak | current-principal SQL scope + opaque cursors + shared-cache tests |
| duplicated external effect | operation/effect idempotency + ambiguity journal |
| closure loses obligations | non-mutating preflight + monotonic stages + owner blockers |
| agent self-escalation | Feature 011 operator-only management actions |
| invented reauthentication | typed unavailable response until reciprocal Feature 007/011 contract |
| stale dependency schema | exact HEAD/path/digest/publication-state drift gate |
| evidence upload/privacy expansion | D87 URL owner contract plus D109 evidence files through Feature 027; no multipart/blob path in Feature 017. |
| suspended identity accidentally released/transferred | D88 distinct staff capability, no timer, no inherited data |
| query collapse at scale | bounded projections/cursors + 100k query-plan gates |
| inaccessible optimization | real-browser accessibility matrix remains a hard gate |

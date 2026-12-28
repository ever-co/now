# Feature 022 Verification Quickstart

Feature 022 contains six independently gated subsystems. Verification MUST preserve `blocked`, `absent`, and `enabled` per subsystem; no package-wide badge may infer that one successful subsystem completes another.

## Preconditions

1. Resolve the exact product SHA and Feature-022 package fingerprint.
2. Record exact semantic versions and package digests for `F006-BEST-TAG-RANK-v1`, `F006-PAID-RANK-ACTIVATION-RECEIPT-v1`, `F007-SEED-RIGHTS-CONTINUATION-v1`, `F009-SEED-PUBLIC-ACTIVATION-ELIGIBILITY-v1`, `F010-REFERRAL-LEDGER-v1`, `F010-PAYMENT-RAIL-CAPABILITY-v2`, `F011-F022-ACTIONS-v1`, `F012-SEED-LEGAL-RIGHTS-v1`, `F015-PURCHASED-TIME-v1`, `F016-PUBLIC-DISCOVERY-D88-v1`, `F018-NORMALIZED-BUSY-CONSUMER-v1`, `F019-NOTIFICATION-DELIVERY-RECEIPT-v1`, and `F020-ACTION-SURFACE-REGISTRY-v1`. A missing or drifted reciprocal contract is `absent`, never a local mock; the new seed identifiers remain unavailable until their owning packages publish them.
3. Materialize every applicable decision from `approval-gates.md` with decision id and value/config digest. D61 invite-first/public-figures-off, D65 shell behavior, D74 best-tag-rank Overall, D88 release/reissue, D95 additive rank identity and D96/D98 place/language/query-parameter law are fixed inputs, not open gates. OG022-02/07/08 remain open and therefore real personal-data import, notice, capability, claim/delete/object routes and activation workers remain absent.
4. Provision isolated synthetic databases and the D24 deterministic corpus. The generator MUST refuse production configuration and report per-named-relation counts, distributions and digests.
5. Provision protected provider credentials only in the designated secret-backed environment. Evidence records provider/tool versions and receipt digests, never secret values.

## Required command contract

Implementation MUST expose same-SHA commands for all sixteen evidence lanes:

```text
test:contracts:feature022
test:unit:feature022
test:db:feature022
test:search:100k
test:search:1m
test:seed:100k
test:calendar:100k
test:overall:100k
test:referral:100k
test:security:feature022
test:freebusy:protected
test:rail:protected-real
test:e2e:feature022
test:a11y:feature022
test:selfhost:feature022
test:fault-restart-soak:feature022
verify:feature022
```

Each run record binds environment, command, start/end instants, exit, tool/DB/provider versions and artifact digests. `verify:feature022` strictly validates the manifest and MUST reject skipped/timed-out protected lanes, undersized corpora, stale SHA/digests or an invalid subsystem state.

## Golden path

1. Generate search corpus A at a canonical public high-water, activate it atomically, and prove identical ordered ids/fields across HTML, REST, MCP and assistant. Rebuild B while mutating, suspending, deleting and D88-releasing subjects; prove no stale identity generation survives.
2. In an isolated synthetic-only environment, prove the production gate rejects import first. Then import one marked non-public-figure invite-first fixture with immutable provenance, rotate its suppression key, retry and ambiguously deliver Article 14 before applying one confirmed F019 receipt, and keep every partial state private. Resolve the exact-purpose F007 claim continuation; byte-match one F006 D95 rank claim/generation, F009 subject/identity eligibility and F012 legal/audit receipt; atomically activate exactly that seed; and verify independent D96/D98 place/language projection. Repeat with wrong purpose/account/seed/rank/generation and prove zero mutation.
3. Connect the protected synthetic Google account, transiently choose calendars with CalendarList, then issue only bounded randomized FreeBusy queries. Prove selected-calendar/window/generation fences, interval union, revoke/outage state and zero Event-resource content or operation.
4. Build D74 Overall from exact Feature-006 tag-rank and Feature-016 D88 generations. For each coordinate, choose the minimum eligible tag-rank position, use immutable tag id then public subject id for ties, and prove no formula, score, sales, hours, earnings or prior-holder input.
5. Freeze scanner-safe referral attribution, settle the approved canonical trigger, call the exact F010 ledger port once, and reconcile an F010 correction. Feature 022 stores only an opaque caller-safe receipt link and never writes accounting state.
6. In the protected environment, consume F010's complete real P2 capability matrix and present only opaque enabled options. Inject ambiguity after external start and prove F010 preserves/reconciles the frozen rail without a second charge or payout.

## Exact known-bad controls

Run all twenty-two unique controls and require the declared nonzero exit plus artifact: private seed leak; personal-seed gate bypass; public-figure import; claim/delete/object purpose substitution; duplicate-or-ambiguous notice treated as delivered; suppression active/prior-key rotation bypass; forged/account-wide paid-rank activation; seed-rights oracle or missing Feature-012 audit; place/language collision or empty-combination discovery; stale tombstone; D88 reissue inheritance; cursor drift; OAuth state replay; forbidden Event API invocation; event-content storage; wrong D74 best-tag choice; duplicate referral; self/linked referral; authority substitution; private no-store leak; forged rail; and cross-rail retry. Omitting, renaming or duplicating a control invalidates evidence. Separately mutate the expected product SHA/package/dependency/config/decision digest and prove the evidence verifier rejects each stale binding.

## Browser and resilience matrix

Desktop/mobile/no-JS evidence covers search/filter/cursor with `place`/`lang`, canonical populated query views and empty-board discovery absence; private-seed nonexistence; scanner GET; explicit claim/delete/object POST; neutral unknown/expired/wrong-purpose/wrong-recipient/replay responses; Feature-012 rights; calendar connect/select/revoke/outage; D74 disclosure; referral issuance/landing/state; and opaque rail availability. Run keyboard, 320px, 400%-zoom, screen-reader, reduced-motion and D65 shell/LCP/no-keystroke-loss controls. Self-host and fault/restart/soak lanes must exercise clean bootstrap, migration rerun, worker/API restart, notice lost response/ambiguity, receipt/idempotency replay, lease loss, provider outage and recovery against the same corpus. Browser success cannot replace DB, provider, scale or authority evidence.

## Evidence output

Emit strict `artifacts/feature022/evidence.json` with exact SHA, package fingerprint, per-feature dependency version/digest/status, approval gate decision/config digests, six independent subsystem states, all sixteen lane run records, named-relation corpus manifests, provider simulation flags and all twenty-two known-bad outcomes. Redact credentials, OAuth tokens, raw queries, seed contacts/capabilities/recipient digests, private receipt IDs and provider identifiers.

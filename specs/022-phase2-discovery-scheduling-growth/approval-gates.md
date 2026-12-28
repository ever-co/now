# Feature 022 Decision Gates

Feature 022 is six independently disabled capabilities. Approval is a recorded decision ID plus immutable config/value digest; prose or an unrelated green test run is not approval.

| Gate | Open question | Evidence before approval | Disabled state |
|---|---|---|---|
| OG022-01 Search | query/filter fields, ranking/disclosure, moderation, raw-query analytics/retention, freshness/SLO and backend-upgrade threshold | 100k/1m plans, parity, rebuild/catch-up, tombstone and privacy evidence | bounded public exact/prefix fallback; no raw-query retention |
| OG022-02 Seeds | post-MVP non-public-figure source classes/fields, proof per source, immutable provenance shape, organic-collision integration/fail-closed handling under F007/009/016 law, invite-first cohort mechanics and exact D95 rank identity used for one-seed activation; D61 values and upstream identity/handle/confusable laws cannot be changed here | counsel decision, source/provenance sample, F006/F007/F009/F012/F016/F019/F020 reciprocal package digests, private-route probes, purpose/rank/notice/expiry/suppression/organic-collision races and D96/D98 place-language projection evidence | no real personal-data import, notice dispatch, capability issuance, claim/delete/object route or activation worker |
| OG022-03 Calendar | Google OAuth verification timing, exact read-only FreeBusy/CalendarList scope(s), selected-calendar defaults, outage policy and freshness | provider contract, consent copy, forbidden Event-operation/field scans, DST/revoke/poll/quota evidence | manual schedule only; integration absent |
| OG022-04 Overall | D74 best-tag-rank placement, exact explanatory copy and projection version | independent minimum-position/tie/D88 recomputation suite | Overall absent; paid rank and already-ruled sorts remain |
| OG022-05 Referrals | amount/currency, expiry, attribution mode/window, exact settled trigger, tax/accounting, legal terms | accounting/legal decision, self/link/ring/concurrency/reversal evidence | no codes, attribution or credit |
| OG022-06 Rail | provider, corridors/currencies/actions, routing/risk and protected acceptance matrix | non-simulated exact-SHA receipts for every required operation/ambiguity | Feature-010 Phase-1 rail only |
| OG022-07 Privacy/legal | per-subsystem legal bases, Article 14 versus marketing workflow/confirmed-delivery rules, deletion/object/retention/export/audit and D60 distinction | current Feature-012 legal/retention policy package version/digest, exact `F012-SEED-LEGAL-RIGHTS-v1` and `F019-NOTIFICATION-DELIVERY-RECEIPT-v1` reciprocal digests, policy/counsel IDs and ambiguous-delivery/suppression-key-rotation evidence; no local substitute | personal-data import/integration and every seed rights/notice route or worker disabled |
| OG022-08 Operations | provider quotas/caps/backoff/breaker/alerts and product SLO values | load/provider fault evidence with measured values | conservative breakers and no completion claim |

## Decision record template

```yaml
gate: OG022-XX
decision_id: DEC-...
approved_by: <approver>
approved_at: database-or-signed-record-time
value_or_config_digest: sha256:...
legal_or_accounting_reference: null
evidence_sha: <exact product SHA>
evidence_artifacts: []
rollback: <disable flag/config generation>
```

## Change control

- Any changed parameter creates a new config/program/projection/capability version and reopens the affected evidence lane.
- Search, seed, calendar, Overall, referral and rail can roll back independently without deleting canonical facts.
- Provider documentation or a research recommendation cannot select a product policy.
- A gate remains blocked if a required protected lane is skipped, simulated, stale or bound to another SHA/config digest.
- OG022-02/07/08 are currently unresolved. A compiled module, environment toggle, staff capability, sample fixture or same-named local interface cannot make personal-data seeding reachable; route/worker registration itself is gated.
- The Feature-022 identifiers for F006/F007/F009/F012/F019 are required consumer shapes only. They remain unavailable until the owning package publishes a reciprocal semantic version and digest; Feature 022 cannot implement the producer side or treat these names as approval.

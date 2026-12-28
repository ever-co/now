# Feature 022 Contracts

| Contract | Producer/consumer boundary |
|---|---|
| `openapi.yaml` | Public/caller-scoped HTTP surface; separate purpose-bound F007 claim/delete/object continuations, F012-audited scanner-safe rights, FreeBusy selection, cursor pages and private no-store/no-referrer/noindex |
| `search-document.schema.json` | Canonical public features + exact source/D88 generations -> disposable search projection; non-visible rows are minimal and public serialization strips internal terms/state |
| `seed-activation.schema.json` | Exact typed F006 paid-rank, F009 eligibility and F012 legal-rights receipts -> one seed-generation activation event, never account-wide activation |
| `seed-rights-continuation.schema.json` | Purpose-bound F007 claim/delete/object continuation -> exact operation; no raw capability or interchangeable purpose |
| `seed-notice-delivery.schema.json` | Logical seed notice + idempotency/provider attempt -> confirmed/ambiguous/failed F019 receipt; only confirmed delivery can start a rights clock |
| `calendar-freebusy.schema.json` | Bounded fenced FreeBusy poll -> normalized busy overlay; structurally excludes Event resources/content |
| `overall-snapshot.schema.json` | Feature-006 eligible tag ranks + F016 D88 generation -> D74 best-tag-rank list; no score/formula |
| `referral-credit.schema.json` | Opaque F010 ledger receipt -> caller-safe accounting state; no trigger fingerprint |
| `rail-capability.schema.json` | Opaque enabled-only F010 payment option -> presentation; no provider/corridor/config state |
| `feature022-evidence.schema.json` | Exact per-subsystem `blocked|absent|enabled`, dependency/gate digests, run/corpus metadata and known-bad controls -> release gate |

All nine JSON schemas use JSON Schema 2020-12, are strict (`additionalProperties: false`) and have a positive fixture plus a one-mutation negative fixture. Validate formats as well as structure. OpenAPI is 3.1.1 and must lint with zero warnings; unresolved external references fail the gate.

## Contract laws

1. Public schemas cannot carry private seed/calendar/referral-counterparty/provider credential fields.
2. Feature 022 cannot use its HTTP API to replace Feature 007 identity/continuations, Feature 011 authority, Feature 012 legal-rights audit, Feature 019 delivery confirmation or Feature 006/009 eligibility and money ownership.
3. Cursor coordinates bind query/filter/version/snapshot and are opaque.
4. OAuth callback accepts code/error only through one-time state. Calendar truth uses bounded CalendarList/FreeBusy polling; Events/watch/sync-token/webhook paths do not exist.
5. Disabled approval-gated or reciprocal-dependent capabilities are absent or return a typed private no-store unavailable result, never sample/default policy.
6. D74 Overall means best eligible tag-rank position and nothing else; any `score`, formula, sales, hours or earnings field is rejected.
7. The evidence negative fixture differs from its positive pair only by one 1m relation count (`999999`), proving the exact scale gate rather than incidental rejection.
8. Each subsystem evidence object admits only its exact dependency and approval-gate set. `absent` requires at least one unavailable dependency; `blocked` requires all dependencies available but retains a reason; `enabled` additionally requires every gate approved and every shared/subsystem-specific scale/provider/browser/accessibility/self-host/resilience lane `passed`. Protected provider lanes require `externalMode: protected`.
9. Evidence examples are schema conformance fixtures, not current product attestations. Current availability comes only from exact same-SHA package digests and executed artifacts.
10. Passed scale lanes admit only the exact named relation sets in `performance.md`, exactly once each, at >=100k or >=1m as applicable; arbitrary/duplicated/combined corpus rows cannot satisfy a lane.
11. Seed activation requires exact producer-published versions and digests for `F006-PAID-RANK-ACTIVATION-RECEIPT-v1`, `F007-SEED-RIGHTS-CONTINUATION-v1`, `F009-SEED-PUBLIC-ACTIVATION-ELIGIBILITY-v1`, `F012-SEED-LEGAL-RIGHTS-v1` and `F019-NOTIFICATION-DELIVERY-RECEIPT-v1`. These are consumer-required shapes, not authority invented by Feature 022; no matching producer means the subsystem and routes remain absent.
12. D95 rank identity is the stable rank claim plus additive generation. D96/D98 place and language are independent coordinates throughout storage, receipts, public projections, filters and canonical links; neither may be inferred from or collapse into the other.

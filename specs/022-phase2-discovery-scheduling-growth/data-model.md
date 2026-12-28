# Feature 022 Data Model

All timestamps use database time, all public ordering uses immutable tie-breaks, and every tenant/account-scoped key begins with the owning scope. IDs below are opaque UUID/ULID values; none is a public authorization token.

## Search projection

### `search_generation`

| Field | Rule |
|---|---|
| `generation_id` | immutable primary key |
| `projection_version`, `ranking_version` | required version strings |
| `high_water_event_id` | rebuild boundary |
| `state` | `building`, `catching_up`, `active`, `retired`, `failed` |
| `activated_at`, `retired_at` | database timestamps; only one active generation |
| `config_digest` | binds tokenizer/filter/ranking policy |

### `search_document`

Key: `(generation_id, market, place_scope, language_scope, kind, public_subject_id)`. `place_scope` is a canonical closed ISO-3166 country/subdivision or the explicit place-unscoped sentinel; `language_scope` is a canonical CLDR-validated BCP-47 language or the independent language-unscoped sentinel. Every row contains projection/source/D88 identity generations, those exact coordinates, public-as-of, indexed-at and `visible|tombstoned|quarantined`. A `visible` row additionally contains canonical public handle/display/summary, normalized internal terms, tags, disclosed public availability and eligible rank coordinates. Tombstoned/quarantined rows are minimal and structurally forbid those display/term fields. The public result serializer emits only visible canonical display fields and never exposes internal terms, tombstone/quarantine state or rank-snapshot IDs. Neither unscoped dimension rolls up scoped rows; `place=de` and `lang=de` occupy distinct columns and indexes. Monetary/rank-spend facts remain on Feature-016 board/profile contracts and are not reconstructed by search. Private contacts, account/operator IDs, seed fields, evidence links and calendar/provider IDs are forbidden throughout. Retired release writes the minimal tombstone in every affected coordinate for the old identity generation before a later holder can project under a distinct generation.

### `search_query_snapshot`

Stores a short-lived opaque snapshot coordinate, canonical query/filter digest, generation/ranking versions, expiry, and last immutable tie-break. It does not store a raw query unless OG022-01/07 explicitly allows it.

Transitions: build generation -> catch up events after high-water -> atomic activate -> retire prior. A tombstone dominates all older source versions.

## Seeded-private lifecycle

### `seed_subject`

Key: `(scope_id, seed_id)`. Immutable provenance fields are source class, opaque source ID, source version, exact permissible-field set, DB collected-at, provenance digest, legal-policy ID/version/digest and `synthetic_run_id|null`; mutable private payload lives in separately allowlisted columns. State is `private`, `notice_pending`, `claim_pending`, `activation_pending`, `activated`, `deleted`, `expired` or `objected`; a source update appends a new source version rather than rewriting provenance. The row stores a suppression lookup key version/digest but never an unkeyed subject hash. It never contains a public profile/listing/handle/rank foreign key before activation. `human_invite_first=true` is required for a human source; `public_figure=false` is a checked invariant for every source, not configurable. Production import requires `synthetic_run_id IS NULL`; corpus entry points require it and cannot call production import/projectors.

### `seed_notice_attempt`

Separates Article 14 notice from marketing using `workflow_kind`, legal basis, template/policy versions, immutable logical notice ID, dedupe/idempotency key, provider operation/attempt IDs, exact `F019-NOTIFICATION-DELIVERY-RECEIPT-v1` version/digest and `queued|accepted|confirmed|ambiguous|failed` state. Retries append attempts under one logical notice and never mint another logical notice/capability set. Only `confirmed` with a provider receipt writes the single DB-time `notice_sent_at`; `queued`, provider acceptance, timeout and ambiguity do not start the D60 90-day clock. Marketing cannot consume a notice permission fact and has a different workflow/template/legal-basis/dedupe namespace.

### `seed_capability`

Stores only a hash of the scanner-safe one-time token plus purpose (`claim|delete|object`), seed/recipient keyed-digest binding, proof type, DB created/expiry/consumed timestamps, immutable proof-receipt binding and generation. Separate partial unique keys prevent one live token from changing purpose or generation. Clean GET only stages a non-authorizing intent and returns a uniform response. Consumption requires same-origin explicit POST, matching F011 action/idempotency and one exact-purpose `F007-SEED-RIGHTS-CONTINUATION-v1` result (`resolveSeedClaimContinuation`, `resolveSeedDeleteContinuation` or `resolveSeedObjectContinuation`). The resolved grant binds principal, purpose, seed, recipient digest, capability generation, proof receipt, continuation and expiry; token/body/login/staff/operator or a different-purpose grant cannot substitute.

### `seed_activation_receipt`

Immutable once-only bridge keyed by `(scope_id, seed_id)` and the activation idempotency digest. It contains the verified organic identity/account/public-subject/generation, typed proof kind/version/receipt, consumed claim capability/continuation generations, byte-matching `F009-SEED-PUBLIC-ACTIVATION-ELIGIBILITY-v1` receipt, `F006-PAID-RANK-ACTIVATION-RECEIPT-v1` receipt, `F012-SEED-LEGAL-RIGHTS-v1` legal package/rights-audit correlation and canonical activation event. The F006 receipt binds one stable rank-claim ID, D95 additive claim generation, settled increment receipt, tag, UTC board day, kind, market and independent place/language coordinates; it contains no account-wide paid boolean and Feature 022 derives no amount or provider fact. All receipt account/seed/public-subject/identity fields byte-match under lock. One transaction creates the receipt, transitions exactly one seed and appends one event; no account-wide update exists. Feature-016 consumers project only the resulting canonical public entity using `/t/{tag}?place=...&lang=...`, emit `rel=canonical`, and add only populated combinations to query-string sitemaps.

### `seed_suppression`

Permanent minimal keyed digest over one canonical cross-source subject normalization, key version, suppression reason class, policy version and DB created-at. It carries no source payload, raw subject or unkeyed hash and is readable only by the private suppression role through a constant-shape membership operation. Lookup computes active/prior keyed digests inside that service before every seed write and notice attempt. Rotation re-HMACs from a protected canonical subject during a bounded migration, proves active/prior parity, and deletes the plaintext working value in the same transaction; alternate source class, case/Unicode form or key version cannot recreate an objected/expired subject.

## Calendar free/busy

### `calendar_connection`

Account-scoped provider plugin reference, adapter version, OAuth grant/scopes digest, encrypted credential envelope/key version, state (`connecting`, `active`, `stale`, `revoked`, `lost`), timezone, selection version, freshness and error class. Provider IDs remain private.

### `calendar_selection`

Opaque selected-calendar references and selection version. CalendarList labels exist only in the immediate private `no-store` selection response and are never persisted. Titles/descriptions/attendees/locations are not representable in retained rows.

### `calendar_busy_interval`

Key: `(connection_id, selection_version, poll_generation, interval_start, interval_end, source_digest)`. Stores only bounded UTC `[start,end)` intervals, timezone/provenance/freshness. Intervals are unioned into a source-versioned normalized overlay for Feature 018; manual guidance is not rewritten and Feature 015 purchased/current-offer truth always wins.

### `calendar_poll_lease`

Key: `(connection_id, selection_version, window_start, window_end)`. Stores fenced owner, DB-time lease expiry, attempt, next-at, poll generation and exact request fingerprint. Only Google CalendarList (transient selection) and FreeBusy query are legal provider operations. No Event resource, watch channel, webhook, message number or sync token has a table/field. Completion rechecks fence, selection and generation under lock; stale responses are audited and discarded.

## D74 Overall ranking

### `overall_projection_generation`

Immutable projection version, exact `F006-BEST-TAG-RANK-v1` and `F016-PUBLIC-DISCOVERY-D88-v1` dependency versions/digests, kind/place-or-place-unscoped/language-or-language-unscoped/market/midnight-UTC-board-day scope, source high-water and activation timestamps. Each unscoped dimension is a distinct coordinate, never a roll-up. No formula, prior, weight, sales, hours or earnings field exists.

### `overall_best_tag_snapshot`

Key: `(projection_generation, board_kind, place_scope, language_scope, market, board_day, subject_id)`, using separate non-null canonical unscoped sentinels internally and `null` only on the wire. Stores the canonical public handle/display name and public identity version, winning tag id/slug, lowest eligible numeric rank position, rank claim/snapshot version, D88 identity generation and public as-of; the winning tag id and subject id themselves are the immutable tie-break coordinate, with no duplicate independently mutable tie-break fields. A list cursor freezes the projection generation and both dimension values so it never performs an unversioned identity lookup. Retire/release tombstones the prior identity generation; a later holder produces a new row from its own eligible claims and inherits nothing.

## Referrals

### `referral_program` and `referral_code`

Program is immutable by version and holds currency/value, expiry, attribution window/mode, exact settled trigger, tax/accounting class and legal terms digest. Code is opaque, hashed/signed, referrer/program-bound and stateful (`active`, `revoked`, `expired`).

### `referral_attribution`

First-party cookieless binding of code/program to an anonymous pre-auth nonce and later canonical actor, with observed-at and frozen policy version. It grants no identity or authority.

### `referral_credit_link`

Feature 022 stores only a private link to the canonical `F010-REFERRAL-LEDGER-v1` receipt: program version, referrer/referred principals, opaque credit id, reason-safe state/as-of and last ledger resource version. Trigger fingerprint, amount reservation/spend/reversal, ledger rows and accounting outbox remain Feature 010-owned and are never serialized to the caller. Shared verified identity/operator/payment principal makes attribution ineligible before the ledger call.

## Payment rail capability

Feature 022 persists no payment-rail capability or evidence table. It consumes `F010-PAYMENT-RAIL-CAPABILITY-v2` and may cache only opaque enabled option id, currency, action, capability version and public copy version for the response lifetime. Provider/corridor/config/state/evidence and frozen money intent stay Feature 010-owned.

## Dependency manifest

The non-domain runtime manifest stores only expected/observed semantic version, package digest, availability and comparison result for `F006-BEST-TAG-RANK-v1`, `F006-PAID-RANK-ACTIVATION-RECEIPT-v1`, `F007-SEED-RIGHTS-CONTINUATION-v1`, `F009-SEED-PUBLIC-ACTIVATION-ELIGIBILITY-v1`, `F010-REFERRAL-LEDGER-v1`, `F010-PAYMENT-RAIL-CAPABILITY-v2`, `F011-F022-ACTIONS-v1`, `F012-SEED-LEGAL-RIGHTS-v1`, `F015-PURCHASED-TIME-v1`, `F016-PUBLIC-DISCOVERY-D88-v1`, `F018-NORMALIZED-BUSY-CONSUMER-v1`, `F019-NOTIFICATION-DELIVERY-RECEIPT-v1` and `F020-ACTION-SURFACE-REGISTRY-v1`. It grants no authority and stores no copied domain record. The seed subsystem requires exactly eight: the F006 paid-rank receipt, F007 seed-rights continuation, F009 seed eligibility, F011 actions, F012 seed legal rights, F016 public discovery, F019 confirmed delivery and F020 surface registry. A mismatch keeps only that subsystem absent and is bound into evidence.

## Invariants

1. Seed, calendar, referral-private and corridor credentials have no public serializer path.
2. Search is a disposable versioned projection; canonical features remain truth.
3. Activation has one unique local receipt for one seed and exact upstream receipt tuple. Referral credit and money-intent rail freeze are Feature 010 receipts; Feature 022 cannot write a shadow ledger, synthesize rank payment, activate by account fan-out, or create a payment capability/provider/money outbox.
4. Corrections append versions/events; they do not rewrite prior evidence.
5. Tenant/account scope participates in every private uniqueness/index definition.
6. Synthetic performance data is marked and rejected by production import/projector entry points.
7. Shared lock order for seed activation is Feature 011 action/idempotency -> seed/capability -> immutable F006/F009/F012 receipt verification -> activation event/outbox. Notice dispatch locks logical notice/dedupe -> attempt -> committed outbox and later applies only a confirmed F019 receipt. Referral money ordering remains Feature 011 -> attribution -> Feature 010 operation/ledger -> outbox; calendar overlay never locks or mutates purchased-time rows.

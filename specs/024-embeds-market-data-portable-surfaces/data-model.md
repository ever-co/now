# Feature 024 Data Model

Feature 024 stores only public projections, delivery/cache metadata and aggregate edition facts. Canonical profile, auction, payment, settlement, moment, moderation and analytics facts stay in their owning features.

## Embed resources

### `embed_runtime_release`

Immutable version, asset URL, byte/SRI digest, compatibility range, compressed bytes, CSP/CORS/cache policy, built-from SHA and state. Snippets pin one release; no mutable script bytes share its URL.

### `embed_projection`

Key `(public_subject_id, projection_version, asset_kind)`. Allowlisted card/ticker/buy fields, public-as-of, source event/version, content digest and `active|tombstoned|suspended`. It cannot represent buyer/account/session/payment-private fields.

### `embed_stream_topic`

Public opaque topic, auction/projection version and cursor generation. Browser subscription state is ephemeral; no visitor identity is persisted.

## Asset delivery

### `portable_asset`

Key `(asset_kind, canonical_subject_coordinate, content_digest, template_version)`. Stores public input digest, canonical source receipt/event, currency/amount when present, buyer opt-in receipt only if ruled, render state, bytes/media digest, cache version and public-as-of. `moment` sources are F018/F019 receipts, not inferred raw events.

### `asset_generation_attempt`

Idempotency/source/template digest, renderer version, bounded resource measurements, result/error class and fallback digest. Secrets/private source payloads are not retained.

### `shields_projection`

Handle/profile, schema/template version, label/message/color/cache/public-as-of and source digest. It is evidence/market status, never endorsement.

## Ever Now Index

### `index_methodology_version`

Decision/digest with exact inclusion/correction, interval, block-duration treatment, currency/FX source/time, kind/locale/category cells, statistics/rounding, privacy threshold, formats, attribution/licence and legal references.

### `index_build`

Edition ID/version, methodology, high-water event, catch-up boundary, source digest/counts, build SHA/config, `building|validated|published|superseded|withdrawn`, timestamps and public edition digest.

### `index_cell`

Key `(edition_id, kind, locale, category, currency, interval, statistic)`. Aggregate value, sample count, suppression state/reason-safe code and source aggregate digest. It cannot carry transaction/profile/buyer IDs.

### `index_correction`

Source correction high-water, prior/new edition, reason-safe category, changed-cell digests and published-at. Prior edition bytes remain auditable.

## Route security policy

### `frame_policy_manifest`

Compile-time/generated route inventory, route class, effective CSP `frame-ancestors`, iframe sandbox/referrer/permissions/navigation policy, config digest and test artifact. Exactly one route template may be frameable.

## D89 absence ledger

No metering table is created. Release evidence carries a decision record `P2-SURF-002=struck_by_D89` plus source/schema/OpenAPI/MCP/SDK/runtime inventories and mutation results.

## Invariants

1. Browser/host hints never establish money/application truth.
2. Buyer identity is absent without exact opt-in receipt and approved display law.
3. Public asset/Index facts carry currency and exact canonical coordinate/source versions.
4. Only `/embed/card/{handle}` can be frameable; checkout is always top-level.
5. Corrections append versions/tombstones; they do not silently rewrite old editions/evidence.
6. No pricing-mode/meter/redemption product state exists.

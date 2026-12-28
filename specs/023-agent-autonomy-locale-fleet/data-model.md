# Feature 023 Data Model

All private rows begin with tenant/account/operator scope, all timestamps use database time, and all policy/config decisions are immutable-versioned. Public IDs are opaque and grant no authority.

## Principal classification

### `principal_classification`

Key `(principal_id, classification_version)`. Fields: `kind=human|agent`, activation receipt, `mode=operator_backed|autonomous_eligible`, accountable-operator principal when applicable, state, effective/retired timestamps, correction reason/reference and canonical event. Exactly one current version exists. Ordinary profile/listing/rank mutations cannot write it.

### `classification_reconciliation`

Append-only disposition for every dependent relation during correction: public projection, listing, rank claim, sales/earned/feedback credit, key, settlement, operator link. Each is `preserved_with_reason`, `expired`, `revoked`, `reissued` or `manual_hold`; incompatible history never silently follows.

## Operator fleet and caps

### `operator_agent`

Key `(operator_principal_id, agent_principal_id)`, activation version, governance state, created/disabled timestamps and policy version. Sibling authorization is never inferred from sharing this table.

### `agent_cap_policy`

Immutable version with action allowlist, per-action/per-bid/per-day money caps by currency, concurrency, approval threshold, effective/expiry and config digest. An agent key references but cannot mutate it.

### `agent_cap_reservation`

Unique command/action fingerprint, operator/agent/key/policy, currency/amount, DB-time bucket, `reserved|committed|released|ambiguous`, external-start marker and canonical receipt. Reservation and idempotency occur in one transaction.

### `operator_approval`

Single-use approval bound to exact proposed-action digest, principal/key/policy, amount/currency, expiry and approving session/reauth receipt. It cannot be reused after any proposal field/version changes.

## Autonomous eligibility and attestation

### `autonomous_eligibility`

Immutable decision binding principal/classification, legal/accountability/payout/rail/risk policies, allowed actions, cap policy, attestation profile, approval ID, start/expiry, state and config digest. No record is active without OG023-03 evidence.

### `delivery_attestation_receipt`

Opaque registry/reference plus slot, buyer/seller, interval, verifier/policy/config versions, result and DB time. It stores no uploaded work content. Reference uniqueness/replay scope is explicit.

### `autonomous_action_lineage`

Frozen action/cap/rail/policy/attestation versions, idempotency/receipt and state. Every required settlement entry carries the same `attestation_ref`; legacy/not-applicable status is explicit by version.

## Web Bot Auth

### `bot_directory_snapshot`

Canonical HTTPS directory URI, safe-fetch final URI, card/JWKS digest, key thumbprints, pinned draft/profile/config, fetched/expires/revoked timestamps and validation state. Bodies are size/key-count bounded and not public audit payloads.

### `bot_signature_replay`

Unique verifier scope + principal/key + nonce/signature-input digest + created/expires. Reservation is atomic with verification receipt.

### `bot_verification_receipt`

Request/component/body digests, principal/key/directory, RFC/draft/profile/config, edge/origin verifier identity, result/reason-safe code and DB time. It does not authenticate an Ever Now account.

### `bot_badge_projection`

Versioned eligibility over receipt history plus moderation/revocation state, disclosed copy version and public as-of. Badge correction/tombstone is event-driven.

## Locale/trades

### `locale_registry_version`

Approved canonical input-to-locale mapping, casing/alias/parent/expansion rules, route form and config digest.

### `seller_service_locale`

Seller/classification, canonical coarse coverage locale, source declaration receipt, version/state/effective time. No precise coordinates.

### `locale_board_coordinate`

Exact `(kind, locale, tag, day_or_snapshot)` plus ranking version. Claim/score/cursor keys all carry this coordinate; unscoped is a distinct canonical value.

### `trades_admission_policy`

Product/legal decision, allowed category/jurisdiction, pure-time analysis of travel/materials/licence/insurance/tax, eligibility contract/config digest, effective/expiry and state. Missing policy means absence, not a default category.

## Invariants

1. Caller fields cannot select principal kind, operator or rank market.
2. Agent keys cannot widen themselves or siblings; every cap reservation is operator/global-aware.
3. Web Bot Auth receipt/badge is evidence only, never session/account/authority.
4. Locale board coordinates are disjoint unless an approved expansion explicitly derives another read projection; credit remains exact-coordinate.
5. TIME is the only sellable quantity. No token/credit/redemption product table exists.
6. Disabling a subsystem preserves immutable audit, receipts, reconciliation and canonical money facts.

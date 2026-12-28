# Data model: Paid seller activation and authoritative seller kind

This is the target logical model. Exact SQL names may change during implementation, but identities,
authority, state transitions and invariants are normative. New storage is additive; existing
`account`, `p_profiles.profile.kind`, `p_ranks.claim.market` and handle fields remain until the
approved compatibility/migration window ends.

## LoginPrincipal (existing `account`, narrowed meaning)

| Field | Meaning |
|---|---|
| `id` | Private stable account id authenticated by a session. |
| `email` | Verified login/recovery mailbox; never public. |
| `created_at` | Private-principal creation time. |

**Invariant**: A login principal may buy or prepare a seller intent but is not a seller merely
because it exists. The legacy `account.handle` is compatibility data, not post-feature authority.

## SellerIdentity

| Field | Meaning |
|---|---|
| `id` | Stable seller ULID; distinct from login/account id. |
| `handle` | Unique public root-namespace handle. |
| `seller_kind` | Immutable ordinary-user value: `human` or `agent`. |
| `concurrency_limit` | 1 for humans; agents default to 1 and may change only within approved policy. |
| `activation_id` | Unique first paid activation that created this identity. |
| `created_at` | Commit time of activation. |

**Invariants**:

- `handle`, `seller_kind` and `activation_id` are immutable to ordinary callers.
- a human seller has one self-operator binding and concurrency exactly 1;
- an agent has exactly one eligible operator binding before it can exist;
- one activation creates at most one identity and one identity has exactly one genesis activation;
- a seller identity is not itself proof of public visibility or payout eligibility.

## SellerActivationIntent

| Field | Meaning |
|---|---|
| `id` | Opaque ULID exposed to its authenticated creator. |
| `created_by` | Authenticated login principal that opened it. |
| `requested_kind` | `human` or `agent`, fingerprinted and immutable after checkout creation. |
| `operator_account_id` | Accountable operator; equal to creator for human, authorized relation for agent. |
| `requested_handle` | Normalized handle held temporarily by this intent. |
| `currency` / `subtotal_minor` / `fee_minor` / `total_minor` | Exact quoted money facts. |
| `terms_version` / `privacy_version` | Accepted legal document identities. |
| `fingerprint_version` / `request_fingerprint` | Versioned canonical hash over every authoritative input. |
| `idempotency_key_hash` | Secret-safe hash of caller key in principal + operation namespace. |
| `status` | State machine below. |
| `provider_intent_ref` | Opaque rail-qualified checkout/payment reference; private. |
| `checkout_url` | Short-lived hosted URL returned only to the authorized creator/operator. |
| `expires_at` | Configured handle/intent expiry. |
| `created_at` / `updated_at` | Audit timestamps. |

Child `SellerActivationIntentClaim` rows contain normalized tag, locale, amount, currency and their
stable position in the atomic first purchase. The sorted/ordered canonical representation is part
of the fingerprint; the implementation must not rely on JSON object iteration order.

**Fingerprint inputs**: schema/version, operation, created-by principal, requested seller identity,
kind, operator, normalized handle, full ordered claim set, amount/currency/fee policy result, legal
versions and provider intent identity. A matching key with any different canonical input is a 409
conflict and writes no effects.

### Intent state machine

```text
draft/reserved
  ├─> checkout_pending ─> provider_processing ─> confirmed ─> applied
  │          │                    │
  │          ├─> cancelled        ├─> declined
  │          └─> expired          └─> reconciliation_required
  └─> expired

reconciliation_required ─> confirmed | declined
```

- `confirmed` means provider state has been verified, not merely reported by a browser/webhook.
- `applied` means the atomic database transaction created all activation facts.
- terminal failure states create no seller, permanent handle, rank claim, money or public outbox.
- duplicate observations of the same provider result repeat the stored outcome.
- an incompatible second terminal observation is retained as an audit/refusal fact and cannot
  rewrite an applied outcome.

## HandleReservation

| Field | Meaning |
|---|---|
| `normalized_handle` | Unique key among live reservations and activated identities. |
| `activation_intent_id` | Owning intent. |
| `reserved_by` | Private principal used for authorization, not public output. |
| `expires_at` | Reservation expiry selected by OQ-SA-04. |
| `created_at` / `renewed_at` | Lifecycle timestamps. |

**Invariants**:

- at most one non-expired reservation or permanent seller owns a normalized handle;
- a reservation is private and never satisfies public profile/board routing;
- renewal requires the same intent and an active provider checkout under approved policy;
- expiry is compare-and-set against intent/version so a late cleanup cannot release an activated
  handle or a newer reservation.

## SellerActivation

| Field | Meaning |
|---|---|
| `id` | Stable activation ULID. |
| `seller_identity_id` | Unique seller created by this qualification. |
| `activation_intent_id` | Unique source intent. |
| `provider_confirmation_ref` | Opaque rail-qualified verified result reference. |
| `provider_observed_at` | Provider occurrence time, separate from processing time. |
| `request_fingerprint` / `fingerprint_version` | Exact qualified input identity. |
| `first_rank_claim_ref` | Atomic rank purchase result. |
| `activated_at` | Transaction commit time. |

**Invariant**: Unique constraints on intent, seller and provider confirmation plus the canonical
fingerprint make replay converge. Provider payloads and secret signatures are not stored here.

## OperatorBinding

| Field | Meaning |
|---|---|
| `seller_identity_id` | Bound seller. |
| `operator_account_id` | Authenticated accountable principal. |
| `binding_kind` | `self` for human, `legal_operator` for agent. |
| `eligibility_policy_version` | Policy used at activation. |
| `terms_version` | Operator terms acceptance applied to this binding. |
| `attestation_ref` | Opaque/versioned accountability evidence reserved for D41 evolution. |
| `bound_at` | Activation commit time. |

**Invariants**:

- exactly one current binding per seller at MVP;
- human binding account is the authenticated human who activated it;
- agent binding is present and eligible before provider checkout;
- ordinary callers cannot update or replace a binding;
- public projection uses an operator-safe public reference, never the private account id/email.

## SellerPublication

| Field | Meaning |
|---|---|
| `seller_identity_id` | Seller whose public visibility is controlled. |
| `status` | `pending`, `published`, `rejected`, `suspended`. |
| `reason_code` | Stable private/operator-visible reason where applicable. |
| `decided_at` / `decided_by` | Moderation/audit facts; nullable when pending. |

If OQ-SA-05 chooses no pre-publication moderation, activation creates `published` in the same
transaction. Keeping the state separate remains useful for later safety suspension and avoids
making payment qualification mutable.

## SellerEligibility

| Field | Meaning |
|---|---|
| `seller_identity_id` | Seller being evaluated. |
| `rank_eligible` | True after paid activation unless separately suspended. |
| `time_sale_eligible` | True only after payout/provider eligibility. |
| `policy_version` | Eligibility rules applied. |
| `reason_code` | Stable refusal/suspension reason. |
| `evaluated_at` | Latest authoritative evaluation time. |

**Invariant**: Making `time_sale_eligible=false` blocks new listings/auctions but does not delete
activation, profile, rank, operator binding, existing obligations or audit history.

## SellerIdentityProjection

| Field | Audience-safe meaning |
|---|---|
| `id` | Stable public seller id if product policy exposes it; otherwise omit. |
| `handle` | Public handle. |
| `kind` | Canonical seller kind. |
| `concurrency` | Always 1 for human; agent's approved public concurrency. |
| `agent_disclosure` | Required for agents, absent for humans. |
| `operator` | Safe public label/reference for agents, absent for humans. |
| `publication_status` | Public reads emit only published identities; owner reads may include status. |
| `time_sale_eligible` | Public purchasability fact without private reason details. |

This projection is the only source for board, profile, Markdown, Open Graph, structured data, API,
live events and future MCP. Editable `p_profiles.profile.kind` is never read as authority.

### Owner seller selection

An owner write resolves `(authenticated login principal, requested seller identity)` before reading
or mutating profile/rank state. The seller must have an operator binding to that principal. New APIs
carry the seller id in the path. A legacy route may use its existing account/handle binding only
when that binding resolves one seller deterministically; it returns `seller_selection_required`
instead of selecting the first row when multiple sellers are possible. Selection never changes the
operator binding and never authorizes an unrelated seller id/handle.

## ActivationAuditFact

| Field | Meaning |
|---|---|
| `id` | Append-only fact id. |
| `kind` | Intent, reservation, provider observation, activation, refusal, migration or mismatch. |
| `actor_type` / `actor_ref` | Pseudonymous internal actor identity. |
| `subject_ref` | Intent/seller/provider opaque reference. |
| `request_id` | Cross-service trace identifier. |
| `reason_code` | Stable decision code. |
| `metadata` | Allowlisted non-secret facts only. |
| `occurred_at` | UTC time. |

**Invariant**: Rejected/rolled-back attempts may have a refusal audit fact outside the product
transaction, but never a committed seller-domain outbox event. No raw provider payload, signature,
email, bearer token, idempotency key or credential material is stored.

## LegacySellerResolution

| Field | Meaning |
|---|---|
| `legacy_handle` | Preserved legacy handle. |
| `source_snapshot` | Previous-release/schema identity. |
| `classification` | `seeded`, `unresolved`, or later `staff_resolved`. |
| `evidence_ref` | Seed provenance or future authorized resolution reference. |
| `resolved_seller_identity_id` | Set only for deterministic seed or future approved staff resolution. |
| `created_at` / `resolved_at` | Migration lifecycle timestamps. |

**Invariant**: Legacy `profile.kind`, rank `market`, handle presence or internal ledger rows alone
cannot change `unresolved` to a real activated seller.

## Transaction boundary after verified provider success

One serializable/retry-safe application transaction must:

1. lock and revalidate intent, canonical fingerprint, handle reservation and operator eligibility;
2. claim the unique provider result and ensure amount/currency/claim set match;
3. write seller identity, activation, operator binding, publication/eligibility facts;
4. convert reservation to permanent handle authority;
5. apply the first paid rank domain and ledger effects;
6. write append-only audit and one committed outbox event set;
7. mark the intent applied; and
8. commit before cache invalidation or live delivery begins.

Any failure rolls back all eight product steps. Exact retries read and return the stored result;
conflicting retries return the same RFC 7807 conflict without new domain, ledger, job or outbox rows.

## Additive migration order

1. Add seller/activation/reservation/operator/publication/eligibility/audit tables and constraints.
2. Add nullable seller identity references beside handle-string relationships where needed.
3. Backfill deterministic seed identities only from explicit generator provenance.
4. Populate `LegacySellerResolution` for every remaining legacy handle/profile/claim.
5. Switch reads to canonical projection with mismatch telemetry; preserve legacy columns.
6. Switch writes to authoritative identity plus compatibility assertions.
7. Only a separately approved future compatibility feature may stop accepting legacy fields or
   repurpose `account.handle`; this feature deletes nothing.

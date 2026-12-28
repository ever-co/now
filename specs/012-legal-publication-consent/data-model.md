# Data Model: Legal Publication and Transaction-Bound Consent

**Status**: Proposed implementation model. Legal content, applicability, retention, and approval values
remain product/counsel gates. All timestamps used for ordering are PostgreSQL-derived.

## Design Rules

1. Published legal artifacts and receipts are append-only.
2. History references immutable ids and digests, never a “current” pointer.
3. Applicability resolves to exactly one package under a lock and post-lock database time.
4. Consent is bound to one canonical action fingerprint and idempotency identity.
5. A Feature 010 payment operation cannot exist for this flow without its reciprocal receipt binding;
   success effects cannot exist without the exact qualifying operation, authenticated provider
   observation, original receipt, and `provider_outcome_state=succeeded`/`application_state=applied` path.
6. Foreign keys do not cascade-delete documents, packages, receipts, payment-operation correlations, ledger rows, or
   required audit history.
7. Private signing keys and raw signed-out e-mail addresses are not legal-table fields.

## Entity Relationships

```text
legal_document 1 ── * legal_document_version * ── * legal_package_version
                              │                         │
                              │                         ├── * legal_package_document
                              │                         ├── * legal_package_act
                              │                         └── * legal_applicability_rule
                              │                                      │
publication_approval * ───────┘                                      │
publication_key 1 ───────────── signature                             │ resolves
                                                                     ▼
legal_challenge 1 ── 0..1 consent_receipt 1 ── * consent_receipt_act
       │                         │
       │                         ├── 0..1 payment_operation_binding ── 1 Feature010.payment_operation
       │                         │                              │
       │                         └──────── immutable correlation ┼── account/domain/ledger/outbox
       └── canonical action fingerprint                         │

legal_change_classification ── package predecessor/successor
retention_policy_version ── policy bindings ── evidence classes
legal_audit_record / verification_run / verification_finding ── immutable operations evidence
```

## Publication Entities

### `legal_document`

Stable identity for a document family.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Stable internal identity |
| `kind` | controlled enum, unique | `terms`, `privacy`, `acceptable_use`, `refund_cancellation`, or approved extension |
| `created_at` | timestamptz, DB generated | Audit time |

The enum may expand only through a reviewed migration and package-completeness update. It is not a
free client string.

### `legal_document_version`

Immutable canonical content and approval scope.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Immutable version id used in URLs and receipts |
| `document_id` | non-cascading FK | Stable document family |
| `revision` | nonempty text | Human/legal revision label; not used to infer materiality |
| `locale` | canonical BCP 47 text | Exact content language |
| `source_version_id` | nullable non-cascading self-FK | Exact controlling source for a translation; null for source content |
| `platform_entity` | controlled value | Entity this content names/applies to |
| `market_scope_id` | FK to approved scope | Markets/audiences approved for this version |
| `media_type` | fixed supported value | Canonical representation type/charset |
| `canonicalization` | versioned enum | Exact byte normalization profile |
| `storage_locator` | immutable URI/ref | Existing storage-provider location, never a mutable “latest” key |
| `byte_length` | positive bigint | Canonical byte size |
| `sha256` | bytea(32), unique with scope | Digest of exact canonical bytes |
| `status` | enum | `draft`, `approved`, `published`, `withdrawn`, `superseded` |
| `approved_at` / `published_at` | nullable timestamptz | DB times for lifecycle transitions |
| `effective_at` / `ceases_at` | timestamptz / nullable | Approved content interval; package rules remain authoritative |
| `created_by` | authenticated actor FK | Authoring provenance |
| `schema_version` | positive integer | Interpretation version |

**Constraints**:

- Canonical fields, scope, digest, and locator cannot change after `approved`.
- `published` requires exact-digest approvals and storage re-read/hash verification.
- Translation rows require a source version, independent translation approval, and matching approved
  scope; source update does not mutate or silently advance a translation.
- Withdrawal never deletes bytes or versioned retrieval.

### `legal_market_scope`

An product/counsel-approved immutable set of market/audience facts used by documents and packages.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Stable scope id |
| `scope_schema_version` | positive integer | Fact vocabulary version |
| `canonical_scope` | canonical JSON | Exact approved countries/regions/roles/status requirements |
| `sha256` | bytea(32), unique | Scope integrity |
| `approval_set_id` | non-cascading FK | Product/counsel approval over exact digest |

No client submits `scope_id` as authority. The resolver derives matching facts from their owning
verified sources.

### `publication_approval`

One immutable role decision over an exact artifact digest.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Approval identity |
| `artifact_kind` / `artifact_id` | controlled kind + id | Document, package, rule, retention policy, or change classification |
| `artifact_sha256` | bytea(32) | Exact approved canonical bytes |
| `role` | controlled enum | `owner`, `counsel`, `security`, `privacy`, `translation_reviewer` as gate matrix requires |
| `decision` | enum | `approved`, `rejected`, `revoked` |
| `actor_id` | authenticated admin FK | Approver |
| `reason_code` / `note_ref` | controlled code + restricted ref | Auditable decision without putting privileged advice in general logs |
| `decided_at` | timestamptz, DB generated | Ordering time |

Unique role/actor/artifact/digest constraints and a gate matrix prevent one actor satisfying roles that
must be separated. Revocation is additive; it does not update the original row.

### `publication_key`

Public verification and lifecycle metadata only.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | stable constrained text | Manifest `key_id` |
| `algorithm` | approved enum | Exact signature profile |
| `public_key` | exact-length bytes | Verification material |
| `fingerprint_sha256` | bytea(32), unique | Key identity |
| `valid_from` / `valid_until` | timestamptz | Approved signing interval |
| `status` | enum | `pending`, `active`, `retired`, `revoked`, `compromised` |
| `compromised_at` | nullable timestamptz | Security classification time |
| `approval_set_id` | non-cascading FK | Product/security authorization |

There is deliberately no `private_key` column.

### `legal_package_version`

Signed immutable manifest selected by applicability.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Server-issued package version |
| `revision` | nonempty text | Human-facing revision, not materiality |
| `platform_entity` | controlled value | Contracting/MoR entity |
| `market_scope_id` | non-cascading FK | Approved market/audience scope |
| `locale` | canonical BCP 47 | Exact displayed package language |
| `source_locale` | canonical BCP 47 | Controlling source language |
| `manifest_schema_version` | positive integer | Contract version |
| `canonical_manifest` | canonical JSON/bytes | Exact envelope; signing payload omits digest/signature members |
| `manifest_sha256` | bytea(32), unique | Receipt/package integrity |
| `signature` | exact profile bytes | Detached signature |
| `publication_key_id` | non-cascading FK | Verification key |
| `status` | enum | `draft`, `approved`, `published`, `active`, `withdrawn`, `superseded` |
| `published_at` / `effective_at` / `ceases_at` | timestamptz | Prospective lifecycle |
| `approval_set_id` | non-cascading FK | Exact-manifest approvals |

Manifest immutability begins at `approved`. Status transitions are represented by append-only audit and
activation records; a projection may expose current status, but historic events remain.
`manifest_sha256 = SHA-256(RFC8785(manifest with manifest_sha256 and signature omitted))`. The detached
signature covers `ASCII("ever-now-legal-manifest-signing-input-v1") || 0x00 || manifest_sha256_raw32`; it is
never included in its own digest. Golden vectors cover member order, Unicode/number canonicalization,
digest/signature omission, one-byte changes, wrong payload profile, and current/retired/revoked/compromised
historic-key retrieval through `/v1/legal/keys/{key_id}`.

### `legal_package_document`

Ordered exact package membership.

| Field | Type/constraint | Meaning |
|---|---|---|
| `package_id` | non-cascading FK | Package |
| `ordinal` | nonnegative integer | Canonical manifest order |
| `document_version_id` | non-cascading FK, unique per package | Exact content |
| `required` | boolean | Completeness/visibility rule |

Package+ordinal and package+document-kind are unique. Entity, scope, locale, digest, and status must match
the signed manifest at publication.

### `legal_package_act`

Exact legal actions a package requires.

| Field | Type/constraint | Meaning |
|---|---|---|
| `package_id` / `act_id` | composite primary key | Stable act within package |
| `kind` | controlled enum | Acceptance, acknowledgement, explicit consent, waiver, disclosure, mandate reference |
| `copy_revision` | nonempty text | Versioned presented wording |
| `copy_sha256` | bytea(32) | Exact wording integrity |
| `required` | boolean | Whether omission blocks this action class |
| `separate_control` | boolean | Must be true for waiver/express acts that cannot be bundled |
| `default_value` | constrained null/false | Required affirmative acts may never default true |
| `action_classes` | canonical set | Classes for which act applies |
| `evidence_schema` | canonical JSON | Approved input/evidence requirements |

### `legal_applicability_rule`

Prospective, non-overlapping resolver rule.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Rule identity |
| `package_id` | non-cascading FK | Published package |
| `platform_entity` | controlled value | Exact entity |
| `action_id` / `contract_version` | composite FK to Feature 011 registry | Exact mutation contract |
| `market_scope_id` | non-cascading FK | Approved trusted-fact predicate |
| `locale` | canonical BCP 47 | Exact display/acceptance locale |
| `effective_range` | nonempty timestamptz range | Database-time applicability |
| `priority` | constrained integer | Used only where approved rule classes are intentionally nested |
| `status` | enum | `scheduled`, `active`, `retired`, `withdrawn` |
| `approval_set_id` | non-cascading FK | Rule approval |

Exclusion constraints prevent overlapping active rules over equal resolver dimensions. Resolution under
the publication advisory/row lock must produce exactly one match.

## Action and Evidence Entities

### `legal_action_policy`

Feature 012's legal-policy projection over one Feature 011 action-registry entry. It is not a second
action registry and cannot introduce a route/tool/worker action.

| Field | Type/constraint | Meaning |
|---|---|---|
| `action_id` / `contract_version` | composite primary/non-cascading FK | Exact Feature 011 action contract |
| `side_effect_class` | equality to Feature 011 closed enum | No action-name heuristic or caller declaration |
| `legal_mode` | enum | `commercial_acceptance`, `notice_only`, `rights_preserving`, `internal_evidence`, `not_applicable` |
| `requires_guard` | derived true except approved `not_applicable` | Runtime admission; missing policy fails closed |
| `rights_preserving` | boolean | Prevents commercial acceptance gating logout/privacy/support rights |
| `policy_version` / `approval_set_id` | positive integer + non-cascading FK | Versioned legal classification/provenance |

Feature 011 compares generated route/tool/worker inventories to its registry. Feature 012 compares every
registered action/version to this approved projection; an unknown action or missing legal policy refuses
rather than defaulting to “no legal package.”

### `legal_challenge`

Short-lived display-to-action binding. It may be stored server-side or represented by a signed token
plus one-use state; the contract is the same.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Public opaque challenge id |
| `package_id` / `manifest_sha256` | non-cascading FK + digest | Exact displayed package |
| `action_class` | registry FK | Proposed mutation |
| `action_fingerprint` | bytea(32) | Canonical trusted action binding |
| `idempotency_scope` / `idempotency_digest` | constrained scope + bytea(32) | Retry identity without raw key duplication |
| `principal_hint_kind` / `principal_hint_digest` | constrained nullable fields | Signed-out mailbox uses purpose-separated keyed digest |
| `issued_at` / `expires_at` | timestamptz | DB-authoritative validity |
| `status` | enum | `live`, `consumed`, `expired`, `superseded` |
| `schema_version` | positive integer | Token/fingerprint profile |

Challenges contain no raw e-mail, IP, payment credential, or private legal content. Revalidation after
locking is mandatory; merely possessing a live row/token is insufficient.

### `consent_receipt`

Append-only committed proof.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Receipt id referenced by effects |
| `challenge_id` | unique non-cascading FK | One committed result per challenge |
| `package_id` / `manifest_sha256` | non-cascading FK + digest | Exact package proof |
| `action_class` / `side_effect_class` / `action_fingerprint` | registry FK + Feature 011 closed enum + bytea(32) | Exact action and effect-class proof; money requirement is never inferred from an action-name substring |
| `idempotency_scope` / `idempotency_digest` | unique with action class | Retry uniqueness |
| `principal_kind` / `principal_id` | typed nullable FK set | Legal actor; signed-out may initially be pseudonymous |
| `principal_email_fingerprint` | nullable bytea(32) | Purpose-separated keyed mailbox identity before proof |
| `initiator_kind` / `initiator_id` | typed nullable FK set | Human session, agent key, assistant flow, admin, worker |
| delegated authority snapshot | immutable typed reciprocal FKs/versions | Actor, accountable operator, legal buyer/seller, funding principal, credential/key/tool, mandate, cap reservation, optional approval; exact Feature 011 authority plus the approved CROSS-SPEC-001 mapping to Feature 010-owned fields |
| `surface` | enum | `browser`, `rest`, `assistant`, `mcp`, `worker`, `admin`, `cli` |
| `platform_entity` / `market_scope_id` / `locale` | immutable resolved facts | Applicability proof |
| `amount_minor` / `currency` / `fee_minor` | nullable constrained money tuple | Required together for money actions |
| `committed_at` | timestamptz, DB generated | Legal act time |
| `evidence_policy_id` | non-cascading FK | Approved optional network/device evidence schema |
| `evidence_envelope` | encrypted/restricted canonical data | Only approved/minimized fields |
| `schema_version` | positive integer | Receipt interpretation |

Checks enforce money all-or-none fields, real typed references, one principal form, exact digest lengths,
and immutable update denial. Direct runtime table writes are revoked; one hardened owner-owned function
per schema version validates and inserts receipts/Feature 010 payment-operation bindings in the guarded transaction.

### `consent_receipt_act`

| Field | Type/constraint | Meaning |
|---|---|---|
| `receipt_id` / `act_id` | composite primary key | Exact package act |
| `kind` / `copy_sha256` | must equal package act | Prevents response/copy substitution |
| `response` | typed canonical value | Actual true/false/reference; never synthesized |
| `evidence_ref` | nullable typed restricted ref | Mandate/approval/age proof where approved |
| `recorded_at` | same transaction DB time | Ordering evidence |

The receipt has exactly one of each required launch-document kind and database/application validation rejects
duplicate conflicting act ids even when the JSON objects differ (the schema `$comment` names the additional
application/database invariant consumed by contract fixtures). Required acts must be present. Separate acts cannot be collapsed. A disclosure-only act can prove display
without falsely asserting affirmative consent.

### `identity_continuation_action_intent` binding *(Feature 007 shared boundary)*

Every signed-out money initiation creates or replays exactly one immutable action-intent binding in the
same pre-provider transaction as its receipt. Feature 007 owns the mailbox continuation/token links,
clipped DB expiry, lock order, terminal PII cleanup, and these exact exposed status classes:
`unexecuted`, `provider_started_or_ambiguous`, `provider_terminal_unapplied`, `applied`, `cancelled`,
`expired`. Feature 012 adds no alternate status and no executable browser payload.

| Field | Type/constraint | Meaning |
|---|---|---|
| `action_intent_id` | immutable ULID/text primary key | Stable signed-out action identity |
| `identity_continuation_id` | non-cascading FK | Exact Feature 007 mailbox continuation |
| `consent_receipt_id` | unique non-cascading FK | Exact legal authority |
| `payment_operation_id` | nullable unique reciprocal FK | Present only on the unknown-mailbox paid branch |
| `action_fingerprint` | bytea(32), equality checked | No changed action on resume |
| `created_at` / `expires_at` | DB timestamps, immutable | Expiry clipped at creation to Feature 007's signed action-intent TTL and then-current continuation; equality expired; never extended by later tokens |
| `status` | exact six-state enum above | Cancel/expire may change only `unexecuted`; external-started/ambiguous or terminal-unapplied keeps the continuation nonterminal until reconcile and apply/compensate |

The existing-mailbox branch keeps the intent `unexecuted` and creates no payment operation. The new-mailbox
worker compare-and-sets it before provider I/O and mirrors only the coarse Feature 007 status while Feature 010
retains exact execution/provider/application truth. An GATE-004/CROSS-SPEC-003 mailbox-owned resume/status
carrier is a launch prerequisite; raw intent/provider ids, account existence, or an agent/operator URL are never
returned to the unauthenticated caller.

### `payment_operation_binding` *(Feature 010 import; no shadow lifecycle)*

Feature 010 owns the immutable operation, attempts, provider observations/objects, orthogonal execution,
provider-outcome and application states, webhooks, inspection, reconciliation, compensation, and safe
projection. Feature 012 stores only reciprocal legal correlation and cannot introduce a second intent/fact table.

| Field | Type/constraint | Meaning |
|---|---|---|
| `consent_receipt_id` | unique non-cascading FK | No operation without committed consent |
| `payment_operation_id` | unique reciprocal FK to Feature 010 | Exact durable execution identity |
| `action_fingerprint` | bytea(32), equality CHECK/function | No rebinding |
| `platform_entity` / `rail` | equality to operation/receipt | Payment contract |
| `amount_minor` / `currency` | equality to operation/receipt | Exact money tuple |
| `created_at` | same pre-provider transaction DB time | Ordering proof |

The existing-account branch has no binding/operation. A worker may claim only the bound Feature 010
operation and must reload/verify receipt/package/action/entity/money/principal/delegation before provider I/O.
The mapping from Feature 011's legal buyer/seller snapshot to Feature 010's current actor/accountable/funding
fields is a named CROSS-SPEC-001 prerequisite; a migration cannot assert equality to a nonexistent or
ambiguous singular legal-principal field.
Account birth additionally requires the same operation to be `kind=capture`, one immutable authenticated
provider observation that advanced `provider_outcome_state=succeeded`, and matching domain subject. The
post-success transaction advances `application_state pending->applied` with account/proof/domain/ledger/outbox.
`setup_instrument`, `onboard_payee`, `authorize`, action-required, pending, ambiguous, simulated, or
caller-supplied status is structurally ineligible.

### Effect correlations

Every account-birth proof, qualifying Feature 010 operation/observation, claim/bid/slot/domain record, ledger entry, and
transactional outbox event resulting from a covered action adds non-null `consent_receipt_id` and
`legal_package_id` (or a constrained reciprocal correlation table where an existing append-only hash
format cannot be changed without a version). Database constraints or hardened functions ensure crossed
action/entity/package references cannot commit.

### `purchased_time_legal_snapshot`

One immutable one-to-one legal/eligibility snapshot for every purchased slot. It prevents a later
listing, package, or refund-policy change from moving the boundary or changing the accepted consequence.

| Field | Type/constraint | Meaning |
|---|---|---|
| `slot_id` | unique non-cascading FK | Purchased slot |
| `purchase_receipt_id` / `package_id` | non-cascading FKs | Exact purchase acceptance |
| `end_at` | timestamptz | Ruled eligibility boundary copied from the immutable purchased slot |
| `response_window_policy_id` / `response_window_policy_version` | non-cascading FK + immutable version | Approved exact window rule/version |
| `response_deadline` | timestamptz | Deterministically derived deadline |
| `silence_release_act_id` | package-act FK | Exact disclosed consequence |
| `refusal_refund_act_id` | package-act FK | Exact immediate-refund consequence |
| `seller_appeal_act_id` | package-act FK | Exact post-refund appeal disclosure |
| `refund_terms_sha256` | bytea(32) | Exact amount/fee/legal wording binding |
| `refund_amount_minor` / `refund_fee_treatment` | checked money + enum | Exact disclosed immediate refund |
| `appeal_policy_id` / `appeal_policy_version` | non-cascading FK + immutable version | Exact seller-contest path |

The package for `purchased_time.purchase` must contain exactly one applicable post-slot policy, and purchase
must atomically create exactly one snapshot plus receipt; zero/multiple policy or snapshot matches fail before
the Feature 010 operation. The response-window policy cannot be activated without GATE-005 values.
`response_deadline` must be strictly after `end_at`; changing seller settings/current policy cannot update it.

### `post_slot_money_decision`

Append-only, mutually exclusive terminal decision for the post-slot window.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Stable decision/finalization identity |
| `slot_id` | unique non-cascading FK | Exactly one terminal release/refund decision |
| `kind` | enum | `silence_release` or `buyer_refusal_refund` |
| `request_receipt_id` | non-cascading FK | Original purchase plus typed current decision evidence |
| `eligibility_time` | timestamptz | Post-lock DB clock used for boundary decision |
| `response_deadline` | timestamptz | Must equal immutable snapshot |
| `refund_or_release_operation_id` | reciprocal non-cascading FK | Exact Feature 010 release/refund operation and outcome/application state |
| `created_at` | timestamptz, DB generated | Commit time |

A hardened decision function locks slot/snapshot, samples DB time, and permits exactly one branch:
refusal only when `end_at <= db_now < response_deadline`; silence release only when
`db_now >= response_deadline` and no valid refusal won the lock. No `frozen` transition exists.

### `seller_refund_appeal`

Append-only appeal opened only after a `buyer_refusal_refund` decision exists and its immediate refund
fact is durable.

| Field | Type/constraint | Meaning |
|---|---|---|
| `id` | ULID/text primary key | Appeal identity |
| `post_slot_decision_id` | non-cascading FK | Must reference buyer-refusal refund |
| `seller_id` / `opened_by` | reciprocal typed FKs | Authorized seller/agent principal and initiator |
| `appeal_policy_id` | non-cascading FK | Exact approved policy/version |
| `reason_code` / `evidence_refs` | approved typed values | No unbounded public disclosure |
| `status` | enum | `open` or `decided`, with additive decision event |
| `opened_at` | timestamptz, DB generated | Must be after durable refund fact |

Opening an appeal never updates, delays, or reverses the refund. Any later financial remedy requires a
separate approved staff-authority action, legal guard/receipt, Feature 010 money command, and immutable audit.
The legacy `/v1/slots/{id}/resolve` handler is retained behind an always-disabled compatibility gate and
returns 410 with zero writes. A staff decision locks an already-durable appeal; it can reject, record a
non-money uphold, or request separately authorized remedy review, never author a first-instance refund.

## Change, Retention, and Audit Entities

### `legal_change_classification`

Immutable predecessor/successor decision with exact digests, approved change class, notice/re-consent
flags, outstanding challenge/intent treatment, effective time, and product/counsel approvals. It never
derives materiality from `revision`.

### `retention_policy_version` and `retention_policy_binding`

Canonical signed/approved policy specifying evidence class, jurisdiction/scope, purpose, active/archive
periods, legal-hold behavior, pseudonymization, authorized roles, and destruction method. Bindings attach
the policy in force to receipts/evidence without rewriting it. Numeric periods remain unactivatable until
COUNSEL-006/Approval.

### `legal_hold`

Append-only issue/release events over explicit evidence scopes, with authority, legal basis reference,
reason code, issued/released database time, and audit correlation. A hold blocks destruction but does not
grant broad read access.

### `legal_audit_record`

Hash-linked or otherwise integrity-protected append-only admin audit for drafting approval, publication,
activation, withdrawal, key lifecycle, rule/change/retention changes, export, and verifier execution. It
contains ids/digests and restricted reason references, not document drafts or private advice.

### `verification_run` and `verification_finding`

Read-only verifier boundary:

- run id, tool/schema version, input export digest, start/end DB or signed artifact time, record counts,
  deterministic summary digest, and actor/mode;
- finding sequence, artifact kind/id, reason code, expected/actual digests where non-sensitive, related
  receipt/action ids, and severity;
- no repair flag or mutation capability.

## State Transitions

### Document/package publication

```text
draft → approved → published → active → superseded
                    │          │
                    └──────────┴→ withdrawn
```

- `approved` locks canonical fields.
- `published` requires storage hash, complete approval set, active signing key, signature verification,
  no placeholders, and complete package membership.
- `active` is prospective applicability activation under overlap locks.
- `withdrawn` blocks new resolution but preserves retrieval/verification.
- Corrections always create a new id; transitions do not unlock rows.

### Challenge and receipt

```text
live ──valid guarded commit──→ consumed + receipt
  ├──DB expiry───────────────→ expired
  └──approved change─────────→ superseded
```

Only one transition wins after locks and a post-lock DB clock sample. Expired/superseded challenges
produce no receipt/effect. A lost response after commit returns the same receipt on idempotent replay.

### Signed-out payment

```text
consent-bound initiation
  ├── existing canonical mailbox → receipt + unexecuted action intent + login continuation → terminal no-charge
  └── new canonical mailbox      → receipt + action intent + Feature 010 payment operation binding
                                      ├── decline → terminal no-account
                                      ├── ambiguous → reconcile, no-account yet
                                      └── durable success → atomic account birth + action + ledger + outbox
```

Canonical mailbox and action locks make two new-mailbox payments serialize. The second observer rechecks
account existence after lock; once the first succeeds and creates the account, later initiation follows
the existing-account no-charge branch unless it is the same idempotent action.

### Post-slot automatic settlement

```text
before end_at                         → ineligible for post-slot refusal/release
end_at ≤ DB time < response_deadline  → buyer refusal wins: immediate auto-refund
DB time ≥ response_deadline           → silence wins: auto-release
buyer-refusal refund durable          → seller may open staff appeal (refund remains complete)
```

The refusal and silence jobs acquire the same slot decision lock and use one post-lock DB clock sample.
Retries return the one stored terminal result. GATE-005 thresholds/policies are typed but disabled until
approved; no development-data default becomes active.

## Required Database Invariants

- Exactly one active applicability match; exclusion constraint plus resolver assertion.
- No published package references draft/unapproved/withdrawn/mismatched document versions.
- No required affirmative act defaults true.
- Receipt act set equals the applicable package-required act set for the action class.
- Receipt package, entity, action fingerprint, idempotency, and money tuple cannot change.
- A provider-bound Feature 010 payment operation requires exactly one receipt and matching
  action-intent/fingerprint/entity/money tuple; neither this package nor Feature 007 creates a shadow
  provider-intent lifecycle.
- Existing-account no-charge terminal cannot have a payment operation, money/domain/ledger/general-event
  correlation.
- Account birth from the signed-out flow requires one provider-success fact and reciprocal qualifying
  payment proof; magic-link proof alone is rejected.
- Post-success domain/ledger/outbox effects share one finalization identity and commit/roll back together.
- One purchased slot has one immutable `end_at`/response-policy/package snapshot and exactly one mutually
  exclusive silence-release or buyer-refusal-refund terminal decision.
- A seller appeal cannot exist before the immediate refund fact and cannot block, cancel, or mutate it.
- No cascading deletion from mutable account/profile tables into legal evidence.
- Runtime roles cannot publish, approve, sign, alter immutable artifacts, or write receipt rows directly.

## Index and Scale Plan

- Applicability: GiST/exclusion over effective range plus btree/entity/action/locale/scope selectors.
- Challenges: live partial index by id/expiry; unique idempotency/action fingerprint; bounded cleanup index.
- Receipts: unique action/idempotency, package/time, principal/time, Feature 010 operation correlation; no search by
  raw e-mail.
- Provider intents: partial indexes by actionable state/lease and provider idempotency identity.
- Verification: artifact ids/digests and correlation indexes; export in stable keyset order, not offset.
- Seed at least 100,000 rows in each qualifying table, analyze, assert plans, benchmark current resolution,
  duplicate receipt lookup, principal history, publication overlap, and offline export/verifier memory.

## Privacy and Access Boundaries

- Public: canonical published documents, manifests, signatures, public keys/lifecycle, version metadata.
- Actor-visible: their receipt and non-sensitive verifier result.
- Restricted legal/security: minimized evidence envelope, mailbox keyed fingerprint, network/device evidence,
  admin reasons, provider raw facts.
- Privileged publication: draft content, approval workflow, signing request; private key remains external.
- Audit export: purpose-scoped, authorized, encrypted, expiring delivery, logged; offline public proof excludes
  raw mailbox/IP/device/provider payload.

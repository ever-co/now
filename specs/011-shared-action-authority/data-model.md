# Data Model: Shared Action Contract and Delegated Operator Authority

## Modeling rules

- All identifiers are opaque UUID/ULID-compatible domain IDs; external representations never expose sequential database keys.
- All policy time uses database UTC. Eligibility intervals are half-open unless an imported feature states otherwise.
- Money is signed/validated `i64` minor units with an explicit ISO-style currency; floating point is prohibited.
- Credential secrets and bearer-like continuation/idempotency material are stored only as cryptographic hashes. Safe prefix/last-four metadata is display-only and never authenticates.
- Action contracts, credential versions, policy versions, legal references, approvals, reservations, audit, and transitions are immutable or append-only. State changes use compare-and-set plus transition history.
- Imported identities are foreign references/ports. Feature 011 does not recreate account, seller, payment operation, ledger, legal package, consent receipt, purchased-time snapshot, or appeal evidence tables.

## Relationship overview

```text
identity_continuation + action_intent (owned by 009/010/012; described by 007)
                                      ├──< action_idempotency ──1 action_run
                                      ├──< action_account_created_inbox
                                      └──0..1 action_intent_account_evidence ──1 account (007)

account (007) ──< credential_family ──< credential_version
      │                    │                    │
      │                    └──── delegated subject + target bindings
      ├──< delegation_policy ──< policy_bound ──< authority_reservation
      │                                      └──< approval_request/grant
      │
action_contract_snapshot ──< action_attempt ──0..1 action_run ──1 action_idempotency
                                  │                │  │  │
                                  └──< action_audit_event        │  │  ├──< action_continuation ──< continuation_transition
                                                   │  ├────< notification_intent ──< delivery_attempt
                                                   └───────< action_projection_event (transactional outbox)

seller identity/operator (009), payment operation/funding/ledger (010),
legal package/receipt/snapshot/appeal (012) are referenced by immutable IDs.
```

## Core value objects

### `ActionKey`

| Field | Type | Rule |
|---|---|---|
| `action_id` | string | Lower-case namespaced identifier; pattern in action schema; immutable meaning |
| `contract_version` | positive integer | Breaking semantic change increments version |

Unique as a pair. Examples in this package are illustrative until OWN-01 closes.

### `AuthoritySnapshot`

Persisted denormalized snapshot used for audit/fingerprint, not a mutable source of truth.

| Field | Required | Description |
|---|---:|---|
| `actor_principal_kind`, `actor_principal_id` | yes | Human, agent, staff, anonymous, or internal worker that initiated |
| `subject_kind`, `subject_id` | action-dependent | Marketplace entity/resource being acted for |
| `accountable_operator_id` | delegated/operator actions | Human account accountable for API/delegated action |
| `legal_buyer_id` | transaction-dependent | Imported owning legal buyer |
| `legal_seller_id` | transaction-dependent | Imported owning legal seller |
| `funding_principal_id` | money-dependent | Imported Feature 010 funding authority |
| `credential_id`, `credential_version` | authenticated external action | Exact credential attribution |
| `staff_capability_ids` | staff action | Exact capability versions consumed |
| `policy_version_id` | delegated/capped action | Immutable active policy version |
| `invocation_surface` | yes | Closed `web`, `rest`, `assistant`, `mcp`, `worker`, or `admin`; `web` maps to Feature 012 `browser` |

Cross-role equality is allowed only where the owning domain explicitly resolves it (for example a human may be actor, operator, and legal buyer). Equality is never assumed by the dispatcher.

### `CanonicalActionFingerprint`

Versioned hash input contains at least:

- fingerprint algorithm/version;
- action ID/version and canonical typed caller input;
- authority snapshot IDs;
- subject/resource versions and target seller/resource IDs;
- amount minor/currency and Feature 010 amount-basis ID where applicable;
- legal package version/manifest digest, action class, receipt/challenge, purchased-time snapshot/policy;
- credential policy, approval, reservation, financial mandate/operation references;
- any handler-declared business version whose change would alter meaning.

The exact request profile is `ever-now-action-request-jcs-v1`: parse UTF-8 JSON only after rejecting duplicate member names, invalid Unicode scalar values, non-finite numbers, and bytes outside the selected input schema; canonicalize with RFC 8785 JCS and hash the exact canonical bytes with SHA-256 rendered as 64 lower-case hexadecimal characters. The exact manifest profile is `ever-now-action-manifest-jcs-v1` with the same rules. Registry digest input is the JCS array of objects containing exactly `action_id`, `contract_version`, and `manifest_sha256`, sorted by UTF-8 action-id bytes ascending and then numeric contract version ascending. Rust and TypeScript must match immutable valid/tampered golden vectors byte-for-byte. Hash algorithm rotation stores the profile/version with the digest and creates a new action contract version where semantics change.

## Persisted entities

### 1. `action_contract_snapshot`

Immutable database evidence of the code registry used for an action.

| Field | Type | Constraint |
|---|---|---|
| `action_id` | text | Part of PK |
| `contract_version` | integer | `> 0`, part of PK |
| `manifest_digest` | bytes/text | Unique for exact canonical manifest |
| `manifest_json` | jsonb | Valid against `action-contract.schema.json` |
| `registered_plugin_id/version` | nullable text | Attribution for plugin contribution |
| `binary_build_id` | text | Build that registered it |
| `first_seen_at` | timestamptz | DB time |
| `retired_at` | nullable timestamptz | Prevents new starts; history stays readable |

The same action/version with a different digest is a startup failure. Retirement never deletes a snapshot or changes completed replay meaning.

### 2. `credential_family`

Stable ownership/rotation grouping; contains no secret.

| Field | Type | Constraint |
|---|---|---|
| `credential_family_id` | ID | PK |
| `credential_kind` | enum | `operator_api_key`, `delegated_agent`, `staff_capability` (human sessions remain Feature 007) |
| `owner_account_id` | account ID | Account/operator that can manage family |
| `agent_subject_id` | nullable subject ID | Required only for delegated agent |
| `staff_subject_id` | nullable staff ID | Required only for staff credential |
| `display_name` | bounded text | Safe operator label |
| `created_at` | timestamptz | DB time |
| `closed_at` | nullable timestamptz | No new versions after close |

Check constraints enforce the subject field matching credential kind. Family is not authorization; only an active version is.

### 3. `credential_version`

| Field | Type | Constraint |
|---|---|---|
| `credential_id` | ID | Stable public safe ID |
| `credential_family_id` | ID | FK |
| `version` | integer | Unique with family, monotonic positive |
| `secret_hash`, `hash_algorithm_version` | bytes/text | Unique secret hash, never returned |
| `safe_prefix`, `last_four` | bounded text | Display only |
| `scope_set_version`, `scopes` | ID + array/join | Closed vocabulary |
| `policy_version_id` | ID | Immutable authority policy |
| `issued_at`, `not_before`, `expires_at` | timestamptz | Explicit DB-time interval |
| `activated_at` | nullable timestamptz | Exactly one current version under safe default |
| `revoked_at`, `revocation_reason_code` | nullable | New starts denied |
| `superseded_at`, `superseded_by_id` | nullable | Rotation attribution |
| `created_by_session_id`, `created_by_account_id` | imported IDs | Human issuer; activation is blocked until the Feature 007 reauthentication interface in OWN-08 is ratified |

Unique partial index permits the approved number of active versions per family. Until OWN-04, that number is one. Lookup indexes use the secret hash and active interval; no query authenticates on prefix/last-four.

### 4. `credential_target_binding`

Immutable rows attached to a credential/policy version.

| Field | Description |
|---|---|
| `binding_id` | PK |
| `credential_id` | Version-specific FK |
| `target_kind` | Closed `subject`, `seller`, `resource`, or `action` |
| `target_id` | Required exact opaque ID only for subject/seller/resource; no wildcard or pattern |
| `target_action_id`, `target_contract_version` | Materialized by the registry compiler from the manifest root only when the schema-valid binding says `action_key_source=manifest_action_key`; caller/manifest duplication is forbidden, and an opaque target ID cannot substitute for the immutable `ActionKey` |
| `effect` | `allow` or `deny`; deny takes precedence |

No unrestricted wildcard is inferred from an empty list. Manifest/policy defines whether empty means no targets or all within scope; default is no write targets.

### 5. `delegation_policy_version`

Immutable operator-wide policy.

| Field | Description |
|---|---|
| `policy_version_id` | PK |
| `operator_account_id` | Accountable operator |
| `version` | Unique monotonic version per operator/policy family |
| `scope_set_version`, `maximum_scopes` | Upper bound for credentials |
| `approval_rule_json` | Typed, schema-validated; numeric/default fields gated |
| `effective_at`, `expires_at`, `superseded_at` | DB-time validity |
| `created_by_session_id` | Human session; authority widening remains blocked until OWN-08 supplies a Feature 007 reauthentication proof interface |
| `previous_version_id`, `change_reason_code` | History |

The dispatcher applies the strictest manifest, policy, and credential restriction. Policy changes never rewrite old action attribution.

### 6. `authority_bound`

One immutable cap/restriction row belonging to a policy or credential version.

| Field | Type / rule |
|---|---|
| `bound_id` | PK |
| `policy_version_id` / `credential_id` | Exactly one owner or explicit intersection row |
| `action_id/version` | Optional action filter |
| `subject_kind/id`, `seller_id`, `resource_kind/id` | Optional target dimensions |
| `currency` | Required for amount bound |
| `max_amount_minor` | `i64 >= 0`; exact basis via `amount_basis_id` |
| `amount_basis_id` | Imported Feature 010 versioned policy |
| `period_policy_id` | Approved named calendar/rolling policy |
| `max_actions` | Optional count bound |
| `approval_above_minor` | Optional, same currency/basis |

Exact amount basis, period, overlaps, and replenishment remain disabled until OWN-02. A bound cannot mix currencies.

### 7. `authority_period`

Materialized period instance used for serialization.

| Field | Description |
|---|---|
| `authority_period_id` | PK |
| `operator_account_id`, `policy_version_id`, `bound_id` | Aggregate namespace |
| `period_start`, `period_end` | Half-open DB-time interval |
| `currency`, `amount_basis_id` | One money domain |
| `committed_minor`, `reserved_minor`, `action_count` | Nonnegative counters with overflow checks |
| `lock_version` | CAS/diagnostics; row lock is authoritative |

Unique index on the full namespace and interval. Dispatcher locks periods in canonical `bound_id, period_start` order to avoid deadlocks.

### 8. `authority_reservation`

| Field | Description |
|---|---|
| `reservation_id` | PK |
| `action_run_id`, `bound_id`, `authority_period_id` | Unique logical reservation references |
| `fingerprint_digest/version` | Immutable binding |
| `amount_minor`, `currency`, `amount_basis_id` | Exact frozen amount |
| `status` | `pending`, `committed`, `released`, `expired`, `superseded` |
| `expires_at` | Nullable; behavior gated by policy |
| `created_at`, `terminal_at` | DB time |

Unique constraints prevent two live reservations for the same run/bound. A reservation transition updates aggregate counters atomically and appends a transition audit. No negative counter is permitted.

### 9. `approval_request` and `approval_grant`

`approval_request` is the durable pause; `approval_grant` is the immutable decision.

| Approval request field | Rule |
|---|---|
| `approval_request_id`, `action_run_id` | Unique IDs |
| `operator_account_id`, actor/subject/legal IDs | Frozen authority |
| `action_id/version`, `fingerprint_digest/version` | Exact action binding |
| `amount_minor/currency/amount_basis_id` | Nullable only for non-money approval |
| `legal_package_version_id`, `receipt_id`, `policy_version_id` | Exact context |
| `status` | `pending`, `approved`, `denied`, `expired`, `consumed`, `cancelled` |
| `expires_at`, `maximum_uses` | OWN-03; safe mechanism is one use |

`approval_grant` records the operator session, the separately validated Feature 007 reauthentication proof reference once OWN-08 is closed, decision, time, optional bounded reason, and its own digest. Until then the grant path is disabled; no invented header/claim is stored as proof. Atomic unique/conditional constraints allow at most the approved use count; changed fingerprint cannot consume it.

### 9a. `action_attempt`

Append-only request-attempt evidence allocated after an exact credential authenticates inside the transaction and before any authorization denial or replay result. This makes FR-059 persistable even when no executable `action_run` is created.

| Field | Description |
|---|---|
| `action_attempt_id` | PK; one per authenticated HTTP/tool/worker attempt, including replays |
| `action_run_id` | Nullable non-cascading FK; null for pre-run denial |
| `action_id/version`, `manifest_digest`, `side_effect_class`, `surface` | Fixed registry binding |
| authority snapshot columns | Actor/subject/operator/legal/funding/credential/capability when safely resolved; nullable facts stay explicitly null |
| `correlation_id`, `request_id`, `trace_id` | Required attempt linkage |
| policy/bound/approval/reservation/legal/mandate/payment/idempotency/continuation refs | Nullable safe references resolved before the outcome |
| `outcome`, `problem_code`, `occurred_at` | Stable redacted result and post-lock DB time |

Each `action_audit_event` references exactly one attempt and may reference its run. An authenticated denial commits its attempt+audit transaction with zero domain/idempotency/effect writes; inability to persist either returns `evidence_persistence_failed`. An unauthenticated unknown/malformed credential creates no actor-attributed row and only bounded non-identifying security telemetry. Exact idempotency replay creates a new attempt/audit event but never a second logical effect.

### 10. `action_run`

Central immutable-attribution record plus CAS outcome.

| Field | Description |
|---|---|
| `action_run_id` | PK and external correlation-safe reference |
| `action_id/version`, `manifest_digest` | Exact contract |
| `surface`, `surface_mode`, `side_effect_class` | Registry-derived |
| authority snapshot columns | Actor/subject/operator/legal/funding/credential/capability |
| `correlation_id`, `request_id`, `trace_id` | Observability linkage |
| `canonical_request_hash` | Pre-business idempotency comparison |
| `fingerprint_digest/version` | Full frozen meaning when resolved |
| imported IDs | Seller/operator binding, mandate/payment operation, legal package/receipt/snapshot/appeal |
| `status` | State machine below |
| `provider_outcome_state` | Nullable persistence field using Feature 010's exact enum `not_started`, `action_required`, `pending`, `succeeded`, `declined`, `failed`, `reversed`, `unknown`; public contracts map it explicitly to Feature 010's `provider_outcome` field |
| `application_state` | Nullable when no payment applies; otherwise exact Feature 010 enum `pending`, `not_required`, `applied`, `inadmissible`, `break_required`, `compensation_pending`, `compensated` |
| `as_of_sequence`, `as_of_time` | Monotonic committed projection position and database timestamp |
| `safe_result_json` / `problem_json` | Schema-validated and redacted |
| `started_at`, `updated_at`, `completed_at` | DB time |

**State machine**:

```text
received
  -> awaiting_legal
  -> awaiting_approval
  -> awaiting_external
  -> resuming
  -> committed
  -> rejected
  -> ambiguous
  -> failed

awaiting_* -> resuming -> committed|rejected|ambiguous|failed
ambiguous -> awaiting_external|committed|failed (provider truth/reconciliation only)
terminal committed/rejected/failed cannot execute again
```

An exact replay reads the stored safe terminal/pending representation. State transitions use expected prior status and append history; no adapter updates this table directly.

### 11. `action_idempotency`

| Field | Description |
|---|---|
| `idempotency_id` | PK |
| `namespace_kind` | `accountable_authority_action_version` or `identity_continuation_action_intent_version` |
| `authority_namespace_id` | Accountable operator/human/internal capability for the ordinary kind; exact opaque `identity_continuation_id` plus `action_intent_id` tuple for signed-out acquisition |
| `action_id/version` | Namespace |
| `key_hash`, `hash_algorithm_version` | Caller key hash for ordinary authenticated work; future private `F010-IDENTITY-CONTINUATION-PORT-v1` deterministic key hash for signed-out acquisition, never browser supplied; current T075 forbidden |
| `canonical_request_hash` | Conflict detection before business lookup |
| `action_run_id` | One logical run |
| `state` | `claimed`, `pending`, `completed`, `ambiguous`, `expired` |
| `first_seen_at`, `last_seen_at` | DB time |

Unique `(namespace_kind, authority_namespace_id, action_id, contract_version, key_hash)`. Raw or canonical e-mail is never stored in this externally observable namespace or logs. Retention/expiry is a policy gate; records protecting money/authority/legal side effects cannot expire while replay ambiguity remains possible.

### 11a. `action_account_created_inbox`

Durable Feature 011 consumer state keyed by unique immutable `account_created_source_event_id`: imported `identity_continuation_id`, `action_intent_id`, `account_id`, `account_creation_proof_id`, `settled_payment_operation_id`, source `occurred_at`, `payload_sha256`, `status` (`received`, `leased`, `applied`, `dead_letter`), `lease_owner`, `lease_expires_at`, `lease_fence`, `attempt_count`, `last_problem_code`, `received_at`, and `applied_at`. Insert verifies the source event's signed schema/version and exact tuple before dedupe. Claim/update uses database time, `FOR UPDATE SKIP LOCKED`, and a fenced lease; the same source-event ID with different payload digest or tuple is a terminal integrity incident, never an overwrite. The consumer transaction locks the inbox row, inserts or matches the evidence row, and marks `applied` atomically. A crash before commit leaves the inbox row retryable; a crash after commit observes `applied` plus the same evidence row. Reconciliation reads the owning durable source-event log and settled proof, inserts only missing inbox rows, and never infers identity from Feature 011 evidence.

### 11b. `action_intent_account_evidence`

Append-only, non-authoritative evidence owned by Feature 011: exact imported `identity_continuation_id`, exact imported `action_intent_id`, settlement-created `account_id`, `account_creation_proof_id`, `settled_payment_operation_id`, `created_at`, and unique immutable `account_created_source_event_id` FK to the applied inbox row. The owning Feature 007/010 account-birth transaction atomically creates the account+proof and durable source event; it never attempts an after-commit direct insert here. The Feature 011 consumer locks the inbox row and inserts this relation plus the inbox `applied` transition in one transaction. Crash before commit replays the same event, crash after commit returns the existing row, and reconciliation compares settled action intents/account proofs to source events, inbox rows, and evidence rows and repairs only the missing consumer state. It never rewrites the original idempotency namespace, never stores canonical e-mail, and can never authenticate or grant account authority. The known-mailbox branch emits no account-created event, inserts no row, starts no charge, and returns only the owning neutral login continuation.

### 12. `action_continuation`

| Field | Description |
|---|---|
| `continuation_id` | Safe reference exposed only after current-principal authorization; never a signed-out mailbox selector |
| `action_run_id`, `action_id/version` | Frozen action |
| `continuation_kind` | `legal`, `human_approval`, `payment`, `provider_truth`, `delivery`, `internal_due`, `reconciliation`; login/mailbox continuation remains Feature 007-owned and is not a Feature 011 kind |
| `token_hash` | Nullable for authenticated non-bearer continuation; required for a Feature 011-owned bearer-like link. Signed-out mailbox authority remains entirely in Feature 007 and is not copied or accepted by Feature 011 |
| `owner_authority_id`, `transfer_policy` | Same accountable authority and allowed credential kinds |
| `fingerprint_digest/version` | Immutable binding |
| `status` | `pending`, `leased`, `ready`, `resuming`, `reconciling_unknown`, `completed`, `expired`, `cancelled`, `exhausted`, `failed` |
| `not_before`, `expires_at`, `lease_owner`, `lease_expires_at`, `lease_fence` | DB time and fenced worker claim |
| `retry_policy_version_id`, `max_attempts`, `backoff_seconds`, `ambiguity_timeout_seconds` | Signed OWN-09 policy; production effect disabled until set |
| `attempt_count`, `next_attempt_at`, `last_problem_code` | `attempt_count` equals externally started calls, never scheduling cycles |

Workers claim with `FOR UPDATE SKIP LOCKED`. Enabled policy validation and the database constraint require `cardinality(backoff_seconds) = max_attempts - 1`. Under lock, a claimant may start attempt `N+1` only when stored `attempt_count=N < max_attempts`; it increments/persists attempt number, lease fence, and stable external idempotency identity before I/O. After attempt number `A`, a retry may read `backoff_seconds[A-1]` only when `A < max_attempts`; attempt `A=max_attempts` transitions to `exhausted` (or `reconciling_unknown` when provider truth is unknown) without indexing the array. A stale lease holder cannot finish after its fence changes. Lease expiry returns the same logical effect to eligibility without allocating a new provider key. Crash-before-call adoption reuses the claimed identity; crash-after-call ambiguity reconciles provider truth and never blindly invokes again. Exact values remain null/disabled until OWN-09 closes.

Authenticated-current-principal status uses the action-run GET/SSE projection, and authenticated continuation resume uses `resumeActionContinuation` with the named reference and caller idempotency key after current-principal reauthorization. A signed-out mailbox holder has no Feature 011 public path. It uses Feature 007's clean `GET /login/continue` or exact empty-form same-origin `POST /login/continue`; Feature 007 privately validates its HttpOnly envelope authority and resolves the immutable token-link/continuation/action-intent mapping. Downstream dispatch stays blocked until future private `F010-IDENTITY-CONTINUATION-PORT-v1` supplies server-derived references and a deterministic key; current Feature 010 T075 is rejected. Feature 011 never receives browser raw token/grant, mailbox continuation/idempotency selector, legal-challenge response, or principal substitute, and never exposes identifier-only GET/SSE. Missing/dead/unlinked/binding-mismatched/hidden states remain Feature 007's neutral private/no-store `unavailable` projection.

The future Feature 010 port has only `getIdentityBoundActionStatus` and `resumeIdentityBoundAction`. A Feature 007 private capability submits `feature007_authority_resolution_id`, `authority_binding_sha256`, and `authority_expires_at`; Feature 010 locks/re-reads the immutable link and current payment truth, derives all downstream identifiers/key material, and returns only coarse status to Feature 007. Caller-supplied action/account/operation/provider/legal/idempotency identifiers fail before lookup. No public table/API exposes this input or its resolved mapping.

### 13. `continuation_transition`

Append-only transition log: `transition_id`, continuation/action run IDs, from/to state, actor/internal capability, reason/problem, correlation, provider event/operation reference, and database time. Unique dedupe reference prevents duplicate provider callback transitions.

### 14. `action_audit_event`

Append-only security/legal action evidence.

| Category | Fields |
|---|---|
| Identity | Actor account, subject, operator, legal buyer/seller, funding principal, credential/version, capability grant IDs and canonical capability scope names |
| Contract | Action/version, manifest digest, surface/mode, side-effect class |
| Authority | Scopes consumed, exact target-binding digests, target generation before/after when versioned, policy/bound/approval/reservation references; never raw secret or cap details for unauthorized export |
| Legal/financial | Package/receipt/snapshot, mandate/payment operation/ledger references; no full provider payload |
| Outcome | Accepted/rejected/replay/conflict/pending/ambiguous, safe problem code, database time |
| Correlation | Action run, idempotency, continuation, request/correlation/trace IDs |

Database permissions and append-only triggers prevent update/delete by the application role. Retention and export are COUNSEL-04 gates.

### 15. `notification_intent` and `delivery_attempt`

`notification_intent` is created transactionally with the action:

- stable dedupe key and action/audit references;
- recipient principal/contact-channel reference and recipient reason;
- template ID/version/locale and redacted structured payload;
- required delivery class, retry-policy version/max attempts/backoff/lease fence, and status (`pending`, `delivering`, `reconciling_unknown`, `delivered`, `exhausted`, `cancelled`);
- created/delivered/exhausted database times.

`delivery_attempt` is append-only: provider, stable provider idempotency identity, lease fence, externally started attempt number, claimed/started/finished time, outcome, safe provider code, retry classification, next attempt. It follows the same `A < max_attempts`/`backoff[A-1]` rule and terminal-at-max rule as continuations. Unknown acceptance enters provider reconciliation; it does not allocate another message identity. Provider payload/credential is not stored. Unique `(intent_id, provider, attempt_no)` and provider-message dedupe prevent double logical delivery.

### 16. `action_projection_event`

Outbox-backed D64 status projection created in the same transaction as each visible `action_run` transition:

| Field | Rule |
|---|---|
| `projection_event_id` | Stable opaque event/resume ID; unique |
| `action_run_id`, `audience_authority_id` | Authenticated resource and authorization scope |
| `source_sequence` | Monotonic per action run; unique with `action_run_id` |
| `schema_version`, `event_kind` | Versioned read-model contract; no mutation command kind |
| `provider_outcome_state`, `application_state` | Exact nullable Feature 010 persistence dimensions copied from the committed run; projection serialization maps the former to public `provider_outcome` |
| `as_of_time`, `created_at` | Database timestamps proving freshness |
| `payload_json` | Redacted safe projection only; schema validated |
| `published_at` | Nullable delivery cursor; publication is replayable from outbox |

The realtime endpoint reauthorizes the authenticated current principal at connection and resume, accepts the last delivered event ID, orders/dedupes by `(action_run_id, source_sequence)`, and may replay committed events. A missing/expired resume cursor yields an explicit authenticated fallback to authoritative `GET /v1/action-runs/{id}` with its `as_of_sequence`/`as_of_time`; it never silently invents current state. Signed-out mailbox holders receive neither the action-run id nor an SSE cursor and use only Feature 007's clean coarse status. No projection route accepts state-changing input.

## Imported reference matrix

| Feature 011 field | Owning feature/source | Required invariant |
|---|---|---|
| `account_id`, canonical mailbox/session | 007 | 011 never creates a pre-settlement account, stores canonical e-mail in its namespace, or exposes mailbox existence |
| `identity_continuation_id`, `action_intent_id` | Cross-spec entity described by 007 and owned by 009/010/012 | 007 resolves the immutable mapping; signed-out dispatch stays blocked until 010 adds private `F010-IDENTITY-CONTINUATION-PORT-v1`; current T075 is forbidden; 011 never accepts either from a browser and adds only one non-authoritative settlement evidence relation from a durable account-created event |
| signed-out status/resume authority | 007 `ever-now-continuation-authority-v1`; future 010 private reciprocal port | Clean GET/empty-form POST and private status/resume stay outside 011; no raw token/grant, public identifier route, current-T075 substitution, or second state machine |
| retired handle ID/generation/public state/release result | D88 + 007 future reciprocal `IdentityHandleAdminPort.releaseRetiredHandle` (DEP-007-03) | Public retired 410/sitemap omission is non-executable. 011 binds only `identity.handle.release_retired@1`, exact `staff.handle_retired.release`, action+resource target, idempotency and audit; no reserved release, automatic path, recipient, inherited identity/history state, or shadow handle table/writer |
| `seller_id`, seller operator binding/version | 009 | Immutable binding resolves legal seller/delegate predicates |
| `funding_principal_id`, mandate, `payment_operation_id`, ledger refs, amount basis, provider outcome/application state | 010 | Provider truth and financial continuation remain 010-owned; exact orthogonal states are retained |
| `legal_package_version_id`, manifest digest, consent receipt/challenge | 012 | Included in full fingerprint and audit |
| `purchased_time_snapshot_id`, `end_at`, response deadline/policy | 012 | Server resolver supplies context; caller cannot choose a snapshot; governs refusal/release eligibility |
| `seller_appeal_id` | 012 | Appeal cannot mutate prior refund decision |
| post-win state/handler result | 015 future reciprocal `PostWinActionHandlerPort.handlePurchasedTimeAction` (DEP-015-01) | Input is exact 015 purchased-time-action v1 frozen context; caller transaction/lock token, no nested commit/network I/O; versioned decision/event/optional Feature 010 command result. 011 dispatches/fingerprints/audits; 015 owns finalization, D78 count/appeal, D87/D109 evidence storage (bounded URL/free-text assertions, plus server-issued Feature 027 upload ids on seller appeal evidence once Feature 027 is approved; bytes and client storage locators rejected), and D79 deadline/refusal/release state |
| selected rail mode/decision version | 010 + D77, consumed by 015 | Only Connect Express can produce outward success; facilitated is built but permanently refuses before provider I/O |

Foreign-key use depends on crate/database ownership. If a direct FK would violate an owning module boundary, use an opaque ID plus a resolver and integrity reconciliation; do not copy the entity.

## Global transaction lock order and revalidation

Every action transaction acquires only the applicable groups and always in this order: `(1)` credential family/version or internal/staff capability; `(2)` delegation-policy head/version and target bindings sorted by stable binding key; `(3)` idempotency namespace row; `(4)` action run, continuation, and approval; `(5)` subject/domain aggregate, including Feature 007 retired-handle generation or Feature 015 post-win decision rows, sorted by typed resource key; `(6)` Feature 012 legal snapshot/receipt then Feature 010 mandate/payment-operation through owner-defined deterministic port suborders; `(7)` authority periods/reservations sorted by `bound_id,period_start`; `(8)` append-only attempt/audit/notification/projection inserts. No network I/O is allowed while any lock is held. Imported ports return lock keys and a locked-version token or fail closed; they cannot take an earlier group after a later group.

Database time is sampled after acquiring the first relevant lock. Credential/capability active status, `not_before`/expiry, revocation/supersession, policy head/version, scope/target bindings, subject/operator/legal/funding relations, and imported legal/financial/post-win versions are re-read and validated inside the transaction immediately before replay or handler execution. Revocation/rotation and new dispatch lock the same credential row, so whichever commits first linearizes; no action can begin on a revoked version after revocation commits. An idempotency replay is never returned from a stale pre-transaction authority observation.

## Post-slot constraints

Feature 015 owns the typed post-win handlers and state while owning Feature 012/010 tables enforce one final `refund` or `release`. Feature 011 adds only fixed binding, current authority/idempotency/frozen context, attempt/audit, and projection references. Because the current Feature 015 package publishes the frozen input schema but not the named callable/result contract, DEP-015-01 keeps these actions unavailable rather than allowing a local substitute.

- Buyer refusal predicate: `db_now >= end_at AND db_now < response_deadline`, where the Feature 012 snapshot uses D79's 2h for duration `<8h` and 24h for duration `>=8h`; current authenticated account/session or API credential resolves to the legal buyer/delegate, no final decision. Body identity, Feature 007 login/mailbox authority, payment/action continuation, private caller, and asserted agent/operator are insufficient. Feature 015 atomically records D78's full-charge-including-fee refund and one refusal-count event.
- Due release predicate: `db_now >= response_deadline`, no timely refusal, no final decision, then Feature 015 invokes Feature 010 under D77's Connect-Express-only posture; facilitated mode permanently refuses before provider I/O.
- Seller appeal predicate: durable refund exists, Feature 012 appeal window/policy permits it, legal seller/delegate authorized.
- D87/D109 evidence predicate: appeal is open and seller/delegate is current; input is bounded free text/link strings plus, once Feature 027 is approved, server-issued Feature 027 upload ids for the seller's appeal; every URL is retained exactly as given with database submission time and `unverified`, linked content is never fetched, and no bytes cross this predicate.
- Staff review predicate: D82 is closed, appeal exists, and the credential has the exact current capability for the operation. `appeal.staff_read@1` requires only `staff.seller_evidence.review`; `appeal.review@1` requires only unconditional `staff.escrow_appeal.rule` plus the schema-declared conditional `feature015_decision_context_includes_seller_evidence -> staff.seller_evidence.review`. Feature 015 returns that immutable context fact under the shared locks and the dispatcher revalidates the conditional grant before handler execution. Neither scope implies `staff.refund.issue`. Review/evidence/rate visibility is Feature 015-owned and cannot update refund/payment. D78 automatic suspension threshold remains null/unset.

Target route activation also requires one reciprocal Feature 007 atomic `identity-write-route-inventory-v2` generation. The current candidate declares `slot.refuse@1`'s exact request/202/result but still calls its legacy member `resolveSlotLegacyDisabled`; DEP-007-02 requires `legacyResolvePurchasedTimeDisabled` to match Features 011/012. The immutable v1 preserve-200 baseline remains drift evidence and cannot be silently reinterpreted. `POST /v1/slots/{id}/resolve` has no handler and always produces the private/no-store 410 tombstone with zero mutation.

Concurrency uses locked owning decision rows plus a unique final-decision constraint. The loser returns exact replay or a stable already-decided problem without starting another financial operation.

## Index and query requirements

- Credential lookup: unique secret hash; active version by family; operator/agent/status/expiry management views.
- Registry: PK action/version; digest uniqueness; active action discovery.
- Idempotency: unique namespace-kind/authority/action/version/key; continuation/action-intent and settlement-evidence lookup; pending/ambiguous age index.
- Continuations: partial due index on status/not-before/next-attempt; lease-expiry recovery; action-run and provider-event dedupe.
- Policies/bounds/periods: operator/current policy; exact target/action match; unique period aggregate namespace; deterministic lock order.
- Reservations/approvals: live by action/fingerprint; expiry worker; operator pending console.
- Attempts/audit: attempt PK, nullable run, operator/time, actor/time, action/time, subject/time, correlation/request/run; partitioning only if measured/approved.
- Notifications: partial pending/due and exhausted operator visibility; delivery dedupe.
- Realtime projections: unique run/source sequence and event ID, unpublished outbox scan, authorized run lookup, bounded resume retention/fallback.
- Post-slot due worker: imported Feature 012 deadline partial index. No client-side scan.

Scale tests must prove hot-partition query plans on the D24 power-law corpus with independently asserted `>=100,000` rows in every relation named by FR-070. Counts are reported per relation and per idempotency namespace; a combined fixture count is invalid. An index is not assumed effective merely because it exists; capture `EXPLAIN (ANALYZE, BUFFERS)`.

## Migration, backfill, and rollback

### Additive migrations

1. Create types/tables/checks/indexes/triggers in new immutable migrations.
2. Add nullable action attribution references to legacy records only where needed; do not rewrite applied migrations.
3. Seed code registry snapshots deterministically and fail startup on digest mismatch.
4. Backfill observable legacy action attribution in bounded cursor batches with a `legacy_provenance` marker. Never invent a credential version, legal party, consent receipt, or operator from uncertain data.
5. Validate constraints separately after backfill where Postgres lock duration requires it.
6. Add projection outbox and non-authoritative action-intent/account evidence tables before any producer writes; backfill only an `as_of` snapshot event with explicit legacy provenance and never fabricate missing provider/application dimensions or identity relations.

### Shadow/enforcement states

| State | Behavior |
|---|---|
| `disabled` | Dispatcher unavailable; no new Feature 011 action enabled |
| `observe` | Dispatcher resolves/records a redacted decision comparison; legacy path executes once; external effects never run in both |
| `enforce_read` | Reads use dispatcher; writes remain disabled/observe by registered class |
| `enforce_non_money` | Approved non-money writes use dispatcher |
| `enforce_money` | Only product/counsel-approved money actions use dispatcher/imported 010 mandate |
| `enforce_authority_staff` | Separately approved authority/staff actions |

No state permits a state-changing legacy handler without an in-process dispatcher permit.

### Rollback

- Deploy a schema-compatible earlier dispatcher or set affected writes to fail closed/read-only.
- Do not drop new tables/columns, delete audit/continuation records, rewrite action versions, or revoke completed evidence.
- Continue due external/payment operations through Feature 010 reconciliation even if new starts are disabled.
- Preserve notification workers where needed to deliver already committed intents.
- Preserve projection outbox replay and authoritative polling while any committed event remains unpublished; disable the realtime adapter independently without disabling status reads.
- Keep authority-widening actions fail-closed until the Feature 007/OWN-08 proof interface exists in both the deployed consumer and contract.
- Re-run migration checksum, registry digest, pending continuation, reservation conservation, and legacy-bypass controls before and after rollback.

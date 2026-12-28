# Data model — Feature 019

All timestamps used for state/lease/deadline transitions come from PostgreSQL. All identifiers are opaque
ULIDs unless an existing owner contract specifies otherwise. Runtime roles receive EXECUTE on hardened
transition functions and no direct write to protected tables.

## 1. Notification catalogue and delivery

### `p_integrity.notification_catalogue_release`

| Field | Rule |
|---|---|
| `catalogue_version` | immutable semantic version, primary key |
| `catalogue_digest` | SHA-256 of canonical validated catalogue |
| `scope_registry_digest` | exact Feature 011 dependency |
| `released_at`, `released_by_action_run_id` | immutable authority evidence |
| `launch_state` | `draft`, `policy_blocked`, `active`, `retired` |

### `p_integrity.notification_catalogue_entry`

Composite key `(catalogue_version, entry_id)` where `entry_id` is `N1`–`N25`. Fields include source
event/version range, audience resolver/version, phase, enabled state/prerequisite, urgency, legal-basis
policy state, channel/preference policy, template/locale version, dedupe version, retry/reconcile/DLQ
policy, classification, deep-link action and retention policy. Entries are immutable after release.

### `p_integrity.notification_intent`

| Field | Rule |
|---|---|
| `id` | opaque logical intent id |
| catalogue/source tuple | exact catalogue version/entry plus source event id/type/version/digest |
| audience tuple | subject id/type/role and resolver version; no raw provider address in the key |
| `logical_key` | canonical SHA-256 of the complete unique tuple |
| `state` | state machine below |
| `render_input_digest`, `template_version`, `locale` | immutable chosen artifact inputs |
| `next_eligible_at`, `attempt_budget`, `lease_*` | DB-time retry/claim fields |
| `created_at`, `terminal_at` | immutable/monotonic timestamps |

Unique `(logical_key)`. A source replay or template retry returns this row.

Intent states:

```text
pending -> rendering -> dispatch_ready -> dispatching
dispatching -> provider_accepted -> delivered
dispatching -> delivery_ambiguous -> reconciling -> provider_accepted|delivered|dispatch_ready
dispatching|reconciling -> retry_wait -> dispatch_ready
any nonterminal -> policy_blocked|dlq|cancelled
provider_accepted -> bounced|complained|delivered
```

No transition from `provider_accepted` to `delivered` exists without authenticated provider evidence.
`cancelled` cannot erase attempts.

### `p_integrity.notification_artifact`

Immutable subject/body/action-link metadata keyed by intent and render version. Sensitive values are
encrypted or purpose references; CI/log evidence records digest/length only. Render failures create typed
attempt evidence and never a partially usable artifact.

### `p_integrity.notification_attempt`

Append-only `(intent_id, channel, attempt_number)` with provider adapter/config version, stable provider
idempotency key digest, started/finished time, result class, retry-after, redacted provider reference,
response evidence digest and error taxonomy. Attempts cannot update domain source state.

### `p_integrity.notification_delivery_observation`

Authenticated provider event id/version, intent/attempt correlation, delivery class, provider occurrence
time, received time, payload digest and signature-verification evidence. Unique provider event identity
dedupes repeats. Observations append; a reducer advances the intent monotonically.

### `p_integrity.notification_preference`

Account, catalogue/entry or governed category, channel, preference value, version, policy version and
changed-by action. A constraint rejects preference rows for policy-pending or non-mutable categories.

## 2. Moderation submissions, decisions and cases

### `p_integrity.moderation_submission`

Exact owner subject `(owner_feature, subject_type, subject_id, subject_version)`, normalized content digest,
classification, submitter principal reference, owner publish-action fingerprint, created time and current
screening generation. Unique subject version prevents screening mutable bytes under an old id.

### `p_integrity.moderation_screen`

Immutable submission id plus policy/model/prompt/schema/provider-config versions and digests; state
`pending|running|pass|fail|unsure`; bounded category/rationale codes; timing/token/cost evidence; response
digest; typed failure class. Unique `(submission_id, policy_bundle_digest)` makes replay deterministic.

Only a valid `pass` can mint a one-use `moderation_publish_authorization` bound to the exact owner action
fingerprint/subject version. Publication consumption and owner state transition are one transaction.

### `p_integrity.report`

Immutable reporter principal (or ruled anonymous class), subject/version, category, safe narrative digest,
evidence set digest, created time, abuse controls and reporter-visible coarse status. A report never grants
access to a private subject or case.

### `p_integrity.moderation_case`

| Field | Rule |
|---|---|
| `id`, `case_version` | opaque id, compare-and-set version |
| `subject_*` | frozen owner subject/version/digest |
| `state` | `open`, `triage`, `assigned`, `awaiting_evidence`, `decision_ready`, `decided`, `appealed`, `closed` |
| `severity`, `due_at`, `policy_version` | typed policy values; no implicit threshold |
| `required_scope_semantics` | generated, not request-selected |
| `lease_owner`, `lease_generation`, `lease_expires_at` | DB-time assignment lease |
| decision/appeal refs | immutable append-only facts |

Related reports join through `moderation_case_report`; duplicate aggregation never deletes reports.

### `p_integrity.moderation_decision`

Append-only case/subject/case-version, action-run/scope-grant-version, decision/reason/remedy, before/after
owner version, evidence-set digest and timestamp. Typed remedy maps to a single owner command; it cannot
contain free-form SQL, URL, provider or money effect.

## 3. Evidence

### `p_integrity.evidence_object`

Content hash, encrypted opaque storage reference, byte length, declared/detected media type, scan engine/
signature version, scan/quarantine state, evidence-set reference, uploader, owner subject/case and created
time. A unique content hash may dedupe storage without sharing authorization between cases.

States:

```text
upload_pending -> quarantined -> scanning -> clean
quarantined|scanning -> malicious|scan_failed
clean -> retained_policy_pending -> deletion_authorized -> deletion_verified
```

Current D78 evidence cannot leave `retained_policy_pending` because retention is unruled. `deletion_*`
states exist for future ruled policy but no current transition grant is installed.

> **D109:** evidence files have a ruled purge (180 days after resolution;
> resolution OPEN). Proposed with Feature 027: this table is not built; `p_uploads` (Feature 027) holds every
> uploaded file with its retention hold, sealing and purge receipt, and no scanning states run while no
> scanner is ruled.

### `p_integrity.evidence_access_audit`

Append-only viewer account, scope grant/action run, case/evidence object, purpose, decision, IP/security
context digest, opened/closed time and bytes served. It contains no reusable object URL.

## 4. Staff queue projection

`p_integrity.staff_queue_item` is a rebuildable projection with source type/id/version, required semantic
scope, permitted field-class set, priority/due/id ordering tuple and source/correction watermark. It has no
authority role: reads join current Feature 011 grants and mutations re-enter canonical admission.

No `staff`, `is_staff`, `role_tier` or local scope-grant column exists in this schema.

## 5. Risk and integrity credit

### `p_integrity.risk_observation`

Immutable subject, observation type/version, source feature/event/version, occurred/observed time, bounded
typed value or encrypted evidence reference, confidence provenance and dedupe key. IP/device/domain signals
are observations only.

### `p_integrity.risk_decision`

Observation-set digest, policy/version/digest, subject, result class (`observe`, `allow`, `review`, `block`
where ruled), bounded reason codes and created time. The result does not execute a remedy.

When the D78 suspension threshold is unset, refusal-rate policies may emit only `observe`.

### `p_integrity.integrity_adjustment`

Append-only source sale/feedback/rank/archive fact, definition version, adjustment kind (`exclude_linked`,
`exclude_wash`, `buyer_share_cap`, `restore_appeal`, `correct_error`), exact rational/integer deltas for each
credit dimension, effective time, reason decision/action and supersession reference. Original source facts
and ledger/fees remain untouched.

### `p_integrity.integrity_projection_watermark`

Projection/definition id, source watermark, last adjustment id, digest, rebuilt time and status. Public
serializers consume this; a lagging/failed state produces explicit stale/unavailable copy.

## 6. Refusal-rate projection

`p_integrity.refusal_rate_snapshot` stores buyer, policy version, rolling window bounds, completed-purchase
denominator, refusal numerator, exact rational result, source watermark and as-of. It counts all refusals.
No threshold/remedy field exists until approved policy sets one; current downstream is observe-only.

## 7. Analytics dictionary and facts

### `p_integrity.analytics_definition`

Immutable name/version/digest, source feature/event/version, subject/window, allowed dimensions,
distinctness/cardinality, bot/insider/test/integrity policy, correction algorithm, retention, public
precision and visibility. A release has an action authority and launch state.

### `p_integrity.analytics_fact`

Source event identity/version/digest, definition version, classified dimensions, exact integer amount/
duration/count, occurred time, source subject and exclusion class. Unique source/definition prevents replay
double-counting. Raw high-cardinality values are not metrics labels.

### `p_integrity.analytics_correction`

Append-only definition/fact/range correction, typed reason, exact delta or rebuild instruction,
integrity-adjustment reference, authorized action and correction sequence.

### `p_integrity.analytics_projection`

Definition/bucket/dimension tuple, exact value, source/correction watermarks, as-of and status. It is a
cache, never the only copy of an event or correction.

## 8. Global lock and transition order

Every staff mutation takes locks in this order:

1. current Feature 007 session/credential row;
2. current Feature 011 scope grant and action-idempotency row;
3. accountable subject/account row where required;
4. case/submission/evidence/risk target row;
5. owner-domain version row;
6. decision/audit/outbox insert.

Grant revocation uses the same first two positions. Workers lock intent/case/projection rows only after a
unique claim and never hold those locks across provider/model/storage calls.

## 9. Invariants

1. Notification provider calls cannot occur in a domain-source transaction.
2. One logical notification key has one intent and append-only attempts.
3. Provider acceptance is not delivery.
4. AI/staff decisions are bound to immutable subject bytes/version.
5. No current scope means no admin read or mutation.
6. Appeal/evidence review cannot move money.
7. Risk observations/decisions cannot execute remedies.
8. Integrity adjustments cannot update source money/fees/fulfilment.
9. Public counters are reproducible from source facts plus corrections.
10. Policy-pending retention/threshold/preferences have no permissive transition.

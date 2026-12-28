# Data Model: Purchased-Time Fulfilment, Recovery, and Reputation

## Reciprocal post-win port result

`PostWinActionHandlerPort.handlePurchasedTimeAction` consumes exact purchased-time-action v1 inside the
Feature 011 caller transaction and returns `contracts/post-win-action-result.schema.json`. The result has
only `outcome_code`, `post_win_decision_id/version`, ordered immutable `domain_event_ids`, and an optional
`payment_command_id` accompanied by exact Feature 010 `provider_outcome`/`application_state`. It cannot
carry provider payload/credential, browser identity, mutable legal data, transaction control, or a network
effect. Feature 011 revalidates it against action/version/generation/fingerprint/idempotency before commit.

All identifiers are ULIDs unless an existing aggregate uses another stable opaque id. Timestamps are
`TIMESTAMPTZ` sourced from PostgreSQL. Money is `i64` minor units plus currency. Append-only source
facts are never updated/deleted; mutable projections are rebuildable.

## `p_fulfilment.purchased_time`

| Field | Constraint / meaning |
|---|---|
| `id` | Stable purchased billing-block id; unique source win/finalization. |
| `auction_slot_id` | Unique Feature 003 source slot. |
| `buyer_party_id`, `seller_party_id`, `seller_subject_id` | Feature 011/009 legal parties and seller identity. |
| `buyer_operator_id`, `seller_operator_id` | Nullable only for direct humans; historical attribution. |
| `purchase_operation_id` | Feature 010 payment-operation FK. Feature 015 stores no provider object/reference/locator. |
| `platform_entity`, `market`, `amount_minor`, `currency` | Immutable historical commercial facts. |
| `legal_authority_resolution_id`, `legal_package_id`, `manifest_sha256`, `consent_receipt_id`, `purchase_snapshot_id` | Immutable Feature 012-returned authority correlations; never client/current-package derived. |
| `purchased_duration_seconds`, `response_policy_id`, `response_policy_version`, `response_window_seconds`, `response_deadline`, `checkout_window_disclosure_sha256` | Immutable D79 snapshot. `response_window_seconds=7200` iff duration is below 28,800 seconds; otherwise `86400`. Deadline equals effective `end_at + response_window_seconds`, is strictly after `end_at`, and the disclosure digest matches the pre-authorization Feature 012 checkout copy. |
| `source_start_at`, `source_end_at`, `late_finalization_treatment`, `late_finalization_authority_id` | Preserve the concrete promised interval and exact OWN015-008/Feature 012 result. Treatment is `not_late|consented_shift|failed_compensation_required|bounded_automatic_shift`; the last three are disabled without the signed option-specific artifact. A failure does not create a completed generation. |
| `finalized_at`, `created_at` | Same post-lock database instant at which the provider-confirmed purchase fact became a purchased-time aggregate; never provider/client/source schedule time. |

Unique source/effect constraints prevent a second purchased time for one win. Required reciprocal
foreign keys/correlation constraints prevent crossing another purchase's provider or legal proof.
The compatibility migration adds a partial unique index over non-null `p_auction.slot(capture_ref)`;
duplicate legacy values are quarantined and can never authorize finalization until provider-inspected.

## `p_fulfilment.slot_generation`

| Field | Constraint / meaning |
|---|---|
| `purchased_time_id`, `generation` | Composite primary key; generation starts at 1 and increments under aggregate lock. |
| `start_at`, `end_at`, `duration_nanos` | Effective interval with `end_at > start_at`; duration matches exactly. It equals the promised interval unless signed OWN015-008 authority selects consented or bounded automatic shift; no implicit `max(source_start_at, finalized_at)` rule exists. |
| `source_kind`, `source_action_id` | `purchase|reschedule`; immutable origin. |
| `supersedes_generation` | Null for 1, exact predecessor for successor. |
| `accepted_by_buyer_action_id`, `accepted_by_seller_action_id` | Required according to proposal origin/policy. |
| `feature012_authority_resolution_id`, `legal_change_classification_id` | Exact Feature 012 decision that authorized this generation; classification is required for a successor. |
| `controlling_package_id`, `manifest_sha256`, `consent_receipt_id`, `purchase_snapshot_id` | Exact package/proof returned by Feature 012 for this generation. Feature 015 cannot mint or select these. |
| `created_at` | Database time. |

Only one `purchased_time_projection.current_generation` points here; changing current generation is
atomic with accepted proposal, lifecycle/outbox/due-job replacement. The acceptance transaction consumes
a durable Feature 012 legal-change classification; it never queries the currently published package as
a substitute for the original or successor authority.

## `p_fulfilment.lifecycle_fact`

Append-only `(purchased_time_id, sequence)` with `generation`, kind, action/operation, actor/subject/
operator, database time, claimed occurrence time, policy/legal refs, correlation, and allowlisted
metadata. Kinds include purchase finalized, start/end eligible, access version published/acknowledged,
reschedule proposed/accepted/expired, buyer/seller cancelled, evidence/classification changed,
economic decision linked, recovery attention, and correction. A trigger forbids update/delete.

## `p_fulfilment.purchased_time_projection`

Rebuildable current read model: current generation, lifecycle class, access status, fulfilment class,
economic decision id/kind, Feature 010 `payment_operation_id`, internal `execution_state`, internal
`provider_outcome_state`, `application_state`, `continuation_id`, and their API mappings `state` and
`provider_outcome`, appeal status, review eligibility/reveal, last sequence, as-of
time, and projection version. Those money fields are a safe imported Feature 010 projection, never a
Feature 015-owned status or transition. Compare-and-set on `last_sequence`; never source for historical
or provider truth.

## `p_fulfilment.access_instruction`

Versioned private instruction reference: purchased time/generation, author party/actor/operator,
encrypted inline value or existing-storage opaque ref (not both), integrity digest, purpose/privacy
class, created/superseded times, and retention-policy id/version. No public event contains content or
locator. Access log is append-only by principal/action/reason.

## `p_fulfilment.reschedule_proposal`

Immutable proposed start/end and canonical fingerprint bound to purchased time/current generation,
Feature 011 frozen proposer authority reference, Feature 012 original authority references, idempotency
claim, created/expiry gate, and append-only transitions `open|accepted|declined|expired|superseded|cancelled`.
Exact expiry/count/remedy is not enabled before OWN015-004. Acceptance references Feature 012's immutable
legal-change classification and returned controlling package/receipt/snapshot before it creates one
successor generation; no Feature 015 table is a legal package generator.

## `p_fulfilment.evidence_item`

| Field | Constraint / meaning |
|---|---|
| `id`, `purchased_time_id`, `generation` | Stable subject. |
| `kind`, `schema_version` | Closed: party attendance/availability attestation, access delivery/ack, authenticated heartbeat/session interval, approved external attestation, correction/disposition. |
| `authority_resolution_id`, `source_party_id`, `source_actor_id`, `source_subject_id`, `source_operator_id`, `credential_version` | Feature 011-frozen provenance; request bodies cannot provide it. |
| `interval_start`, `interval_end`, `sequence_start`, `sequence_end` | Nullable by kind; checked bounds/order. |
| `integrity_digest`, `signature_ref`, `idempotency_fingerprint` | Replay/tamper controls; raw secret/signature not logged. |
| `privacy_class`, `retention_policy_id/version`, `created_at` | Counsel-governed. |
| `safe_metadata` | Closed allowlist; no task, deliverable, work product, satisfaction, transcript, or quality field. |

Corrections append a new evidence item referencing the prior item; they never replace it.

## `p_fulfilment.fulfilment_classification`

Append-only decision referencing the exact evidence-set digest and policy version. Class is
`full_attendance|buyer_no_show|seller_no_show|partial|cancelled|unresolved`; `partial` also stores
observed intervals but no money fraction. Authority may be system, bilateral attestation, or staff
only if OWN015-006 approves it. Money/reputation consequence references are nullable and prohibited
until the corresponding policy gate is active.

## `p_fulfilment.economic_decision`

One immutable mutually exclusive terminal decision per purchased time/effect generation:

| Field | Constraint / meaning |
|---|---|
| `id`, `purchased_time_id`, `generation` | Aggregate identity. |
| `kind` | `buyer_prestart_cancel_refund|seller_cancel_refund|buyer_refusal_refund|silence_release|buyer_confirmed_release|approved_no_show_remedy`. Gated kinds cannot activate. D89 forbids a partial-remedy/refund kind at MVP. |
| `decided_at`, `boundary_kind`, `boundary_at` | Post-lock database time and exact compared boundary. |
| `action_id`, `idempotency_fingerprint`, `policy_id/version` | Decision authority/replay. |
| `legal_authority_resolution_id`, `legal_package_id`, `manifest_sha256`, `consent_receipt_id`, `purchase_snapshot_id` | Exact Feature 012 purchase/action authority; server-derived. |
| `payment_operation_id`, `payment_operation_kind`, `primary_source_operation_id`, `continuation_id` | Feature 010 operation/continuation FKs and exact Feature 010 kind/source correlation. Buyer refusal is `refund` sourced to the purchase capture; silence release is the approved `transfer`/internal-settle shape. Their owning execution states are not copied into this decision. |
| `amount_minor`, `currency`, `source_allocation_ref` | Exact approved remedy/release. D78 refusal uses the full charge including buyer fee and no buyer deduction. |
| `recorded_at`, `operation_requested_at`, `first_dispatch_attempt_at`, `provider_fact_verified_at`, `application_recorded_at` | Separate imported evidence stages. Only authenticated provider success plus applied balanced ledger truth supports “refunded/released/money moved” copy. |

A unique exclusion/effect claim plus hardened function prevents conflicting refund/release/cancel
decisions. No `frozen` kind exists.

## `p_fulfilment.refund_appeal`

One seller appeal per buyer-refusal refund decision. It requires a durable refund decision and may
open while post-lock database time is strictly before `refund_decision_at + 72h`, regardless of
provider settlement; equality is expired. It never modifies, pauses, reverses, compensates, or creates
money. Fields: Feature 011 frozen seller authority, Feature 012 refs, safe reason, evidence-set digest,
`open|awaiting_staff_authority|under_review|appeal_rejected|appeal_upheld_non_money|
risk_review_required|expired`, `appeal_until`, D82 capability grant IDs/scopes and conditional evidence-context fact, closed decision discriminator,
and timestamps. No column or relation from this table points to a new Feature 010 operation.

## `p_fulfilment.refund_appeal_evidence`

Append-only D78/D87 evidence submitted only by the legal seller to an open appeal. Fields are appeal,
private free text, an ordered list of `{url_as_given, submitted_at, verification_status=unverified}` records,
Feature 011 authority/actor/operator/credential snapshot, server submission time, canonical submission
digest, privacy class, legal hold, and retention state. No binary, media type, protected-storage reference,
remote content, fetched metadata, preview, or scan result exists in this row; evidence files are referenced
by upload id only (below). Until COUNSEL015-002 closes, retention state is `dispute_lifetime_pending_q4`:
retain the submitted URL/text record for the life of the dispute and promise no separate purge deadline for it. Evidence capture requires no staff capability; staff read,
annotation, and decision remain disabled until D82's exact current Feature 011 evidence-read/rule grants are
authoritative, including the conditional second grant for evidence-consuming decisions. Every surface
states that links are unverified and may rot or change. Evidence is not `evidence_item` fulfilment proof and
has no money trigger. The appeal lock plus a database constraint permits at most 100 evidence rows per
appeal; the 101st or a concurrent loser returns `appeal_evidence_limit_reached` without inserting a partial
row. Each row carries at most 65,536 text characters and 32 links, matching the request and staff-view contracts.

> **Evidence files (D109 items 4 and 6)**: proposal, awaiting approval with Feature 027: each row MAY carry an ordered `files` list of `{upload_id, kind, byte_length, verification_status=unverified}` naming files the same legal seller uploaded to the same open appeal through Feature 027. The ids are held **by value**: there is no file table, blob column, storage key, scan column or content digest in this schema, and no cross-plugin foreign key. The file bytes, their sealing, their retention hold and their purge 180 days after resolution live only in `p_uploads` (Feature 027). At most 10 files per appeal; the eleventh fails with `appeal_evidence_file_limit_reached`. Free text, links and this row keep `dispute_lifetime_pending_q4`. Buyer evidence files have no relation here until a buyer evidence step or no-show claim flow is ruled. The appeal record that exists in code today is `p_moderation.appeal` (`crates/plugins/moderation-ai`), not this planned table; Feature 027 links to whichever record is authoritative when the filing surface ships.

## `p_fulfilment.buyer_refusal_rate`

Rebuildable, idempotent risk projection keyed by buyer party and versioned rolling-window policy. It
stores completed-purchase denominator, timely-refusal numerator, window bounds, basis points, source
sequence, and `as_of`. One `buyer_refusal_refund` contributes once by immutable decision id. The staff
view and risk-plugin input carry the basis/window/as-of; no raw appeal evidence is copied. The
`suspension_threshold_basis_points` is nullable and starts null, and `automatic_suspension_enabled`
is false while null. Any later threshold needs the named policy artifact; rate capture never clawbacks
a refund.

## `p_reputation.review_eligibility`

One row per purchased time, rebuilt from provider-confirmed paid/completion state. Stores buyer/seller
directions, reason/state, exact transaction/linkage/policy versions, reveal-policy id/version/deadline
(inactive until OWN015-005), and as-of sequence. Cancelled/reversed/unpaid states are not eligible.

## `p_reputation.review_submission`

Unique `(purchased_time_id, author_party_id, subject_party_id)`. Stores direction, actual actor/
subject/operator/credential, slot tag snapshot, versioned structured fields/content ref/digest,
submitted time, hidden reveal batch id, moderation state, idempotency fingerprint, legal/policy refs,
privacy/retention policy. Unknown fields fail. Hidden bytes are never emitted before reveal.

## `p_reputation.review_reveal`

Append-only batch referencing one/two submissions, trigger `mutual|deadline` (deadline disabled until
approved), policy version, database time, and outbox sequence. Unique per purchased time. Submission
after reveal is rejected unless approved policy explicitly permits it.

## `p_reputation.linkage_decision`

Append-only versioned decision for one purchased time with evidence classes (shared payment
instrument/verified identity/operator; risk hints separately), outcome `weighted|zero_weight|under_review`,
safe reason, policy version, authority, appeal ref, superseded decision, and created time. IP/device/
domain alone cannot produce `zero_weight`. Raw linkage values remain in the owning risk/payment store.

## `p_reputation.review_disposition` and projections

Moderation, correction, author pseudonymization, linkage correction, appeal, and D10 expungement are
append-only dispositions. Public review/profile/board/archive projections are rebuilt from revealed
submissions plus latest authorized dispositions/linkage. Projection rows carry source sequence,
policy version, weight, safe basis, and as-of time; source facts are never deleted.

## `p_fulfilment.recovery_case`

Sanitized cross-system case: kind, purchased time/generation, Feature 011 action run, at most one top-level
Feature 010 payment-operation identity, expected/observed lifecycle/economic state and exact imported Feature 010 `execution_state`,
`provider_outcome_state`, `application_state`, and continuation, plus safe ledger/outbox/notification/reputation
markers, severity, `open|investigating|awaiting_authority|compensating|resolved`, owner capability, next
action, bounded attempts/diagnostics, lease data, and digests. Expected/observed/resolution structures
cannot repeat an operation id. Feature 010 provider object/reference/locator/fact ids never enter this
schema; an internal restricted join remains wholly inside Feature 010 and the view exposes only a boolean
`provider_evidence_available` plus verification digest.

Resolution is one strict discriminated union, not a bag of nullable fields:

| `resolution.kind` | Required, mutually exclusive proof |
|---|---|
| `feature010_fact_applied` | Top-level existing payment operation, protected-evidence verification digest, `application_state=applied`, verification time, safe reason. |
| `separate_compensation_applied` | Top-level operation is the separately authorized compensation operation; protected application digest, `application_state=compensated`, verification time, safe reason. Original-operation linkage stays in Feature 010. |
| `non_money_repair_verified` | Feature 011 repair action run and verified state digest; no money fields. |
| `closed_without_mutation` | Verification run and state digest proving no mutation was required; no action/payment fields. |

Only `state=resolved` permits and requires `resolved_at` plus exactly one variant. A request may select
only an allowlisted recovery command; it cannot submit any result field. The server re-inspects owning
facts and constructs the resolution. A case cannot mark money resolved; it references the Feature 010
fact/application that does.

## Notification, Audit, and Idempotency Correlations

Existing transactional outbox/notification intent/action audit/idempotency rows gain reciprocal
purchased-time/generation/economic-decision/review/appeal refs. Direct uncorrelated lifecycle or money
notifications are database-rejected where feasible. Caller keys are stored only as scoped hashes.
Canonical fingerprints and frozen dispatch context are owned by Feature 011 and include action/version,
resolved authority, Feature 012 authority, current generation, policy, Feature 010 correlation, and
request body; Feature 015 stores their ids/digests only.

Every applicable transition creates exact outbox kinds including `escrow.refusal_recorded`,
`escrow.refund_requested`, `escrow.refund_provider_confirmed`, `escrow.refund_applied`,
`escrow.release_requested`, `escrow.release_provider_confirmed`, `escrow.release_applied`,
`escrow.appeal_opened`, `escrow.appeal_evidence_attached`, and `escrow.appeal_decided`. Notification
delivery evidence is append-only and separate from the intent: `recorded|queued|
provider_accepted|delivered|bounced|failed|exhausted`, with attempt, safe provider result code, time,
and dedupe identity. Only `delivered` proves delivery; no provider message id or raw payload is public.

## State Invariants

1. Old generations, lifecycle/evidence/classification/economic/review/appeal facts are immutable.
2. One current generation, one economic effect per effect class, one review per direction, one reveal,
   one appeal per refusal refund.
3. A completed generation 1 has `end_at > finalized_at` and Feature 012's returned response deadline is
   `> end_at`. If finalization is later than the promised start, exactly one signed OWN015-008 treatment
   applies; without it no completed generation is published. No post-slot response occurs before `end_at`,
   no silence release before deadline, and no buyer cancellation at/after start. DB time is sampled after lock.
4. Feature 010 operation execution, provider outcome, application, continuation, and internal allocation
   are distinct; public `refunded/released/paid` requires the applicable authoritative combination.
5. Buyer refund never depends on seller recovery; appeal and appeal evidence never create or mutate money.
6. Proof contains no task/deliverable/quality; missing proof is not automatically failure.
7. Linked-party money remains intact and review/board weight is zero; source facts remain auditable.
8. Every external/due action is restart-safe under Feature 010 operation or Feature 011 continuation
   identity; Feature 015 never invents an execution lifecycle.
9. Stripe Connect Express is the only outward-money dispatch lane and requires its exact Feature 012
   applicable/published/accepted legal package plus remaining payout-launch controls. Facilitated stays built but
   permanently returns `facilitated_outward_money_permanently_refused` before provider I/O; no package/capability/flag
   can enable it under D77.
10. A post-purchase mutation's legal party comes only from Feature 011's current credential resolution;
    body identity, anonymous state, mailbox/receipt/account proof, and identity/payment/action continuations
    cannot authorize refusal, confirmation, cancellation, reschedule, evidence, review, or appeal.
11. Server-derived allowed actions/deadlines cannot expose an expired refusal/confirmation/appeal, and
    notification audience comes from immutable parties/event type rather than caller-supplied recipients.
12. A timely refusal creates one full-charge refund source allocation, one rolling-rate numerator fact,
    and no automatic suspension while the configured threshold is null.

## Additive Migration

1. Create schemas/tables/constraints/functions and projection versions.
2. Add nullable reciprocal refs to legacy auction slot/job/outbox rows; do not rename/drop columns.
3. Import each legacy slot as generation 1 using stored start/end and mark provider/fulfilment proof
   `verified`, `simulated_prelaunch`, or `unresolved` only from direct evidence.
4. Map legacy `pending/released/refunded`; quarantine `disputed` for explicit migration under the
   D76 ruling—never auto-refund historic rows without approved authority/provider inspection.
5. Shadow-build projections and compare; switch reads; enable actions and Connect Express separately.
   Keep Express provider mutation disabled until its Feature 012 legal artifact, payout-launch controls, and
   protected capture-to-refund test pass. Keep facilitated installed and assert its permanent D77 refusal.
6. Mixed binaries ignore new additive kinds safely; rollback disables writers/jobs but preserves
   reconciliation, buyer obligations, historic verifier, and forward recovery.

# Data model: Durable payment-rail execution and reconciliation

This is a logical model. Exact SQL names may follow repository conventions, but every invariant and
relationship below is normative. All schema changes are additive, plugin-owned where provider-
specific and core-owned where rail-neutral.

## 1. `payment_operation`

One immutable provider action. This row is the source of retry identity and safe recovery; money
fields are required only for movement kinds.

| Field | Type / rule |
|---|---|
| `id` | ULID primary key; generated before the first provider call. |
| `operation_version` | Non-zero small integer; canonical request/state-machine version. |
| `kind` | `setup_instrument`, `onboard_payee`, `authorize`, `capture`, `release`, `refund`, `alternative_refund`, `transfer`, `payout`, `reverse_transfer`, `inspect`, or approved additive value. |
| `actor_principal_id` | Authenticated human/agent initiating the action; never client-selected for another party. |
| `accountable_principal_id` | Human/entity legal buyer or seller operator responsible for the action. |
| `funding_principal_id` | Owner of the mandate/instrument or connected position; normally the accountable principal. |
| `delegated_credential_id/version` | Nullable for direct human actions; immutable agent/API-key delegation snapshot. |
| `mandate_binding_id/version` | Required for off-session agent money after setup; opaque Ever Now binding, not provider/card data. |
| `cap_policy_id/version`, `cap_reservation_id` | Required for delegated spend; reservation is atomic across the accountable principal's keys. |
| `approval_id/version` | Nullable; required when the frozen total exceeds the operator threshold. |
| `beneficiary_binding_id/version` | Required for `alternative_refund`; opaque provider-verified buyer beneficiary/destination binding collected through the approved hosted flow, never bank details. |
| `compensation_policy_id/version` | Required when the child rail/entity differs from its economic source; freezes OQ-PR-02 authority and clearing treatment. |
| `idempotency_scope` | Typed domain scope such as rank claim, auction bid, refund or payout. |
| `idempotency_key_hash` | Stable secret-safe lookup value; raw caller key is never logged. |
| `effect_type`, `effect_subject_type/id`, `effect_generation` | Server-derived single-shot business-effect identity allocated under the domain aggregate lock; never client-selected. |
| `request_fingerprint` | Versioned canonical fingerprint over FR-003. |
| `disclosure_version/source` | Frozen D35/D50 quality/no-warranty copy identity returned by every purchase adapter. |
| `domain_subject_type/id` | Typed owner of the continuation, e.g. rank claim, bid, slot, tranche or withdrawal. |
| `continuation_kind/payload` | Versioned allowlisted internal command; never executable from browser JSON. |
| `rail` | Immutable rail id. |
| `platform_entity` | Immutable merchant/entity id. |
| `amount_minor`, `currency` | Checked money pair; both absent for non-money setup/onboarding and both positive where the movement kind requires it. |
| `payer_account_id` | Nullable only for payee-only operations; Ever Now id, never provider customer id. |
| `payee_account_id` | Nullable only for payer-only operations; Ever Now id, never provider account id. |
| `primary_source_operation_id` | Optional correlation; exact economic attribution lives in `payment_operation_source_allocation`. |
| `provider_key_version` | Version of deterministic `rail + operation id` key derivation. |
| `execution_state` | `requested`, `executing`, `action_required`, `provider_pending`, `retry_wait`, `ambiguous`, `terminal`; owns scheduling only. |
| `provider_outcome_state` | `not_started`, `action_required`, `pending`, `succeeded`, `declined`, `failed`, `reversed`, `unknown`; immutable success is never hidden by domain state. |
| `application_state` | `pending`, `not_required`, `applied`, `inadmissible`, `break_required`, `compensation_pending`, `compensated`; owns domain/compensation truth. |
| `provider_reference_id` | FK to an opaque binding after one is known; never exposed publicly. |
| `authorization_capture_before`, `authorization_window_observed_at` | Nullable except for a verified delayed-capture authorization; exact provider-authoritative deadline and inspection time, never a fixed network guess. |
| `scheduled_close_at`, `authorization_guard_policy_id/version` | Required for hold-lane admission; database-time proof that `capture_before` safely covers close. |
| `slot_start_at`, `slot_end_at`, `slot_duration_seconds`, `max_lead_time_seconds`, `working_availability_version`, `minimum_sale_policy_id/version` | Frozen D36 concrete commitment/lead ceiling and D55 minimum-sale inputs for time purchases; `max_lead_time_seconds <= slot_duration_seconds`, while working availability may move the actual start to its first available moment. |
| `rank_entry_policy_id/version` | Required for rank purchase/reclaim operations; preserves D55's separate $5 USD entry policy while D74 reclaims freeze the entire new quote rather than a delta. |
| `safe_result` | Versioned JSON allowlist returned to owner/replay; no provider payload/id. |
| `failure_class/code` | Stable internal enum and safe code; provider prose kept only in protected attempt evidence. |
| `action_expires_at` | Nullable; action URL/secret itself is not stored in this row/logs. |
| `action_recipient_principal_id` | Accountable operator allowed to receive the transient hosted action; never an agent credential. |
| `safe_create_retry_until`, `recovery_capability` | Adapter-declared bound/mode after which inspect-or-break replaces create retry. |
| `next_attempt_at` | Scheduler input. |
| `lease_owner`, `lease_expires_at` | Compare-and-set executor lease. |
| `attempt_count` | Monotonic diagnostic; not sufficient by itself for idempotency. |
| `created_at`, `updated_at`, `terminal_at` | Database timestamps. |

### Required constraints and indexes

- unique `(accountable_principal_id, actor_principal_id, delegated_credential_id, idempotency_scope, idempotency_key_hash)` with a stable direct-human sentinel for nullable credential;
- unique `(effect_type, effect_subject_type, effect_subject_id, effect_generation)` permanently
  guards one single-shot domain effect even when callers supply different keys. An equivalent conflict
  returns the existing operation; an incompatible fingerprint conflicts before provider work;
- `effect_generation` is issued while the owning domain aggregate is locked. Only a ruled later bid,
  reclaim or replacement transition advances it; client input and generic retry cannot;
- unique `(rail, platform_entity, provider_key_version, id)` by construction and an explicit
  provider-key uniqueness guard in the adapter binding;
- money amount/currency pair present together and amount sign valid for kind; non-money kind rejects both;
- every source allocation exists, is compatible and has the same currency. Rail/entity normally
  match; `alternative_refund` may cross them only with the approved allocation kind, immutable
  compensation-policy version, verified beneficiary binding and balanced bridge/clearing postings;
- agent actor requires accountable/funding principal, versioned live delegation, mandate/cap snapshot
  as applicable; the actor cannot equal a client-supplied arbitrary principal;
- each orthogonal state transition uses compare-and-set from an allowed predecessor; provider
  success cannot regress when application becomes inadmissible/broken/compensating;
- terminal execution has `terminal_at`; nonterminal execution has none, while compensation may remain open;
- provider reference rail/entity agrees with operation;
- partial index on nonterminal `next_attempt_at` and expired leases;
- no delete/update of immutable request columns after insert (database trigger or restricted update
  statement plus a control that bypass attempts fail).
- purchase/reclaim operations require the canonical disclosure version/source; hold-lane operations
  require the scheduled close and guard-policy snapshot used for admission. Time purchases require
  `max_lead_time_seconds <= slot_duration_seconds`, the working-availability version and frozen
  concrete start/end disclosed before money; actual calendar adjustment is not mistaken for the
  authorization horizon. Time-sale amount must meet its versioned per-currency minimum and an initial
  rank claim must meet its separate versioned entry policy (both USD $5 under D55).

## 2. Orthogonal operation lifecycle

```text
execution: requested → executing ↔ action_required/provider_pending/retry_wait/ambiguous → terminal
provider:  not_started → action_required/pending/unknown → succeeded/declined/failed → reversed
application: pending → applied/not_required
             pending → inadmissible → break_required/compensation_pending → compensated
```

Allowed no-op transitions: re-applying the exact fact to its current state returns the stored
result. A terminal dimension never moves backwards. A provider reversal is a verified observation
linked to the original outcome and may advance provider outcome to `reversed`; it never rewrites the
historical success or invents an authenticated actor.

`action_required`, `provider_pending`, `retry_wait`, `ambiguous` and `break_required` are not user
success. Provider `succeeded` means the external kind-specific fact is verified, not that the domain
continuation applied. If provider succeeds after the quote/domain becomes inadmissible, the result
transaction posts the original external fact/obligation, leaves the desired domain transition
unapplied, opens the break and creates the linked compensation intent. Public state derives
`money_moved_compensation_pending`; it never collapses this into generic success/failure.

## 3. `payment_operation_attempt`

Append-only record of each execution/inspection attempt.

| Field | Rule |
|---|---|
| `id`, `operation_id`, `attempt_no` | Unique per operation. |
| `attempt_kind` | `call`, `inspect`, `event_reconcile`, `balance_reconcile`, `manual_retry`. |
| `lease_owner`, `started_at`, `finished_at` | Execution evidence. |
| `request_digest` | Digest of canonical request sent; no provider key/value payload. |
| `outcome_class` | Action/pending/success/declined/retryable/permanent/ambiguous/mismatch. |
| `provider_request_correlation` | Sanitized provider request id if permitted; protected, not public. |
| `provider_reference_id` | Binding learned by this attempt, if any. |
| `safe_error_code`, `protected_error_detail` | Stable code plus retention-controlled detail. |
| `latency_ms`, `retry_after_at` | Metrics/backoff evidence. |
| `actor_principal_id`, `rationale` | Required for manual retry/reconcile. |

Attempts cannot be updated except to finish the same leased attempt. An expired unfinished attempt
remains evidence and a later attempt receives a new number.

## 4. `payment_provider_object`

Opaque provider binding, unique within rail+entity.

| Field | Rule |
|---|---|
| `id` | Internal ULID. |
| `rail`, `platform_entity`, `object_kind`, `opaque_reference` | Unique tuple; opaque reference may be encrypted at rest under approved policy. |
| `operation_id` | Creator/primary owner. |
| `amount_minor`, `currency` | Immutable verified values where meaningful. |
| `payer_account_id`, `payee_account_id`, `source_object_id` | Verified relation graph. |
| `provider_state_class`, `provider_occurred_at`, `last_inspected_at` | Rail-neutral projection only. |
| `authorization_capture_before`, `authorization_window_observed_at` | Exact provider-authoritative delayed-capture deadline and inspection time when available; immutable for the confirmed authorization fact. |
| `raw_digest` | Digest of the last authoritative representation. |

An object cannot change rail/entity/amount/currency/owner/source. A mismatch creates a break. The
capture executor resolves the exact hold binding and uses database time; when the deadline is absent,
near or crossed it re-inspects rather than guessing. An expired/canceled/released object cannot be
captured and its provider truth is applied once.

## 5. `payment_operation_source_allocation`

Immutable many-to-many attribution for child money operations.

| Field | Rule |
|---|---|
| `operation_id`, `source_operation_id`, `allocation_kind` | Unique relation; source kind/state must be compatible. |
| `amount_minor`, `currency` | Positive exact attribution in the same currency as child and source. |
| `source_fact_version` | Exact verified ledger/provider fact being consumed. |
| `created_at` | Database time; row is never updated/deleted. |

The child allocation sum equals its money amount. A cross-rail `alternative_refund_substitution`
allocation names the failed card-refund/capture source plus its approved compensation policy and
beneficiary binding; it never pretends that the bank-push provider reference belongs to the card rail.
Cumulative release/capture/refund/transfer/
reversal/payout use cannot exceed each source's verified available amount. Batched payout and
partial post-settlement refund must name every source explicitly; no FIFO inference is permitted.

### Capture-level reimbursement budget

Each capture has one locked budget row plus append-only/versioned reimbursement allocations. A row
names `mechanism_kind` (`card_refund|dispute|chargeback|alternative_refund`), linked operation or
verified observation, `principal_minor`, `state` (`reserved|provisional|settled|released|reversed`),
state version and optional `replaces_allocation_id`. Under the capture lock:

- active principal in `reserved|provisional|settled` cannot exceed `captured_minor`;
- a failed card refund atomically releases/reverses its allocation and reserves the linked
  `alternative_refund`, so capacity is neither leaked nor briefly reusable by a duplicate;
- won/withdrawn/reversed dispute or chargeback releases/reverses only its own principal allocation;
- partial provisional credits reserve only their exact principal and may later settle or reverse;
- provider fees never consume customer reimbursement capacity.

Provider principal debit/reversal and fee debit are separate append-only observations posted once at
their actual provider balance transition. Provider principal debits may exceed the capture only when
authoritative facts prove a double debit; the excess is preserved as an explicit receivable/loss
break and never as a second buyer credit or restored seller/fee allocation.

## 6. `payment_notification_receipt`

| Field | Rule |
|---|---|
| `rail`, `platform_entity`, `event_id_keyed_digest` | Unique secret-safe dedupe key. |
| `received_at`, `provider_occurred_at` | Both clocks retained. |
| `payload_sha256`, `payload_size` | Always retained. |
| `signature_config_version` | Exact entity secret/config version used to verify; never secret material. |
| `event_class`, `object_reference_digest` | Allowlisted post-verification facts and index digest. |
| `protected_event_locator`, `protected_object_locator` | Minimum retrievable opaque refs, independently retained/protected from optional raw-body policy. |
| `raw_ciphertext_ref`, `raw_expires_at` | Optional only under OQ-PR-04; never normal logs. |
| `processing_status` | `accepted`, `ignored`, `inspection_queued`, `applied`, `failed`; distinct from the HTTP acknowledgement disposition. |
| `operation_id`, `break_id` | Nullable resolution links. |

Signature material and endpoint secret are never stored here. Insert occurs before acknowledgement.
The same event-id digest with another payload digest opens a security break. An orphan/unmatched
event retains its protected locator and opens one break; it is not amount/customer-matched.

The HTTP response is a `NotificationAcknowledgement` with disposition `accepted|duplicate`; it does
not project or reuse this persisted processing lifecycle name. Both dispositions map to the already-
durable receipt, and neither asserts that inspection/application has completed.

## 7. `payment_provider_observation`

Append-only verified provider-initiated fact, separate from an authenticated requested operation.

| Field | Rule |
|---|---|
| `id`, `rail`, `platform_entity`, `observation_kind` | Observation identity and neutral kind: payout reversal, dispute, chargeback, refund balance movement, reserve, adjustment, fee or additive value. |
| `provider_object_id`, `source_operation_id`, `receipt_id` | Exact verified provenance; at least object/receipt required. |
| `amount_minor`, `currency`, `position_key` | Exact affected value/position where financial. |
| `provider_occurred_at`, `observed_at`, `fact_version` | Both clocks and immutable application version. |
| `state`, `break_id`, `response_operation_id` | unapplied/applied/break plus separately authorized response. |

Application is idempotent by provider object + fact version. It may post a verified adjustment,
freeze domain work and open a break/outbox fact, but it never fabricates an actor. Any active refund,
reversal or compensation is a new authorized `payment_operation`.

### `provider_balance_transaction`

An immutable provider-inspected balance fact records the opaque source binding, available/pending/
outbound/reserved position, signed amount+currency, availability time and provider fact version.
Pending refund/payout customer status never substitutes for this table: authoritative observations
may move one or more provider positions before terminal customer settlement.

## 8. Reconciliation

### `payment_reconciliation_cursor`

Unique per `(rail, platform_entity, stream_kind)`. Stores opaque cursor, high-water timestamp,
overlap start, last success, lease and consecutive failures. A cursor update commits with receipts
from that page; it cannot skip a page whose inserts rolled back.

### `payment_reconciliation_run`

Append-only run header with exact rail/entity/type, cursor/time interval, counts, source digest,
started/finished timestamps, status and evidence artifact link. Types: operation, event, object,
balance.

### `payment_reconciliation_difference`

One difference per run/position/object/operation. Stores expected/observed amount+currency or state,
dimension keys, safe classification and linked `payment_break`. Equal-and-opposite positions remain
two differences; no netting.

## 9. `payment_break`

| Field | Rule |
|---|---|
| `id`, `kind`, `severity`, `state` | State: open, investigating, compensating, resolved; never silently deleted. |
| `rail`, `platform_entity`, `currency`, `position_key` | Exact affected dimensions. |
| `operation_id`, `provider_object_id`, `reconciliation_run_id` | Evidence links. |
| `safe_summary`, `protected_detail_ref` | Redacted human surface + protected evidence. |
| `opened_at`, `resolved_at` | Immutable timestamps. |
| `resolution_operation_id` | New compensating operation, when any. |
| `resolution_actor`, `resolution_rationale` | Required approved authority/audit. |

There is no `forced_success` resolution. `resolved` requires a verified converged fact, accepted
documented accounting adjustment through a separately authorized command, or explicit acknowledged
external loss under the approved policy.

## 10. Payer instrument and payee standing

### `payment_instrument_binding`

Stores accountable/funding principal, actor/delegation provenance, rail/entity, opaque provider
instrument binding, usability class, legal/ToS consent + MIT mandate version and timestamps.
`setup_instrument` operation and authoritative inspection create it. No PAN, CVC, bank/routing
number, billing secret or provider client secret may enter the schema. Revocation is append-only/
statused and invalidates new delegated reservations without rewriting historical operations.

### `payment_payee_standing`

Stores payee Ever Now account, rail/entity/currency/corridor, rail-neutral state (`can_receive`,
`needs_hosted_action`, `restricted`, `disabled`), last provider inspection and safe reason code.
Hosted onboarding URL is returned transiently/owner-scoped, not retained in logs/public projections.

## 11. Provider/entity lifecycle and configuration

### `payment_platform_entity_config`

Versioned configuration binds rail/entity, launch market/currencies, provider capability/approval
evidence, statement descriptor `EVER NOW` (or proved provider-normalized equivalent), marketplace
disclosure version, secret references and lifecycle state. Lifecycle is
`enabled|disabled_for_new|draining|fully_disabled`; it never deletes the historical version bound to
an operation. Provider approval evidence explicitly covers platform-balance holding, segregation/
non-spendability, scheduled week/month tranches and late refunds. Missing evidence keeps
the affected live lane disabled.

### `payment_provider_obligation`

A durable projection/counter (rebuildable from source rows) tracks nonterminal operations, receipts,
refunds, disputes, payouts, reconciliation cursors and compensation by rail/entity/config version.
`disabled_for_new` stops selection immediately. `draining` retains historical credential resolution,
notification, inspection and reconciliation. `fully_disabled` requires a zero-open-obligation proof
and proof digest, or an explicit approved broken/loss disposition; otherwise transition fails.

## 12. Domain continuation

A continuation is a closed, versioned internal enum. Examples:

- confirm rank payment and apply claim;
- confirm auction hold and install leader;
- confirm capture and create win/slot;
- confirm release/refund and update displaced-bid money state;
- confirm transfer tranche;
- confirm/fail payout withdrawal.
- confirm pre-start cancellation/refusal/no-show full refund without runner-up;
- confirm a full-price rank reclaim generation;
- settle a linked alternative/bank-push refund after card-refund failure.

The payload stores immutable domain ids/versions, not arbitrary SQL/plugin names or client JSON. On
success the result transaction re-reads/locks the domain aggregate and checks that the continuation
is still admissible. If the provider succeeded but domain application is no longer admissible, the
operation becomes a break and a new compensation is required; provider truth is never discarded.

## 13. Ledger positions and invariants

Logical position keys are rail-neutral; `rail`, entity and currency remain dimensions on every row.

| Account/position | Kind | Meaning |
|---|---|---|
| `rail:platform` | non-posting reporting group | Groups the entity's provider posting children; it is never posted alongside them and therefore cannot double-count the same funds. |
| `rail:connected:{payee}` | provider position; on/off balance decided by OQ-PR-05 | Funds in the seller connected position; never silently assumed to be an Ever Now asset. |
| `holds:pending:{payer}` + contra | memorandum pair or separately classified pair | Confirmed authorization only; never requested hold. |
| `payable:{payer}` | liability | Captured buyer money not allocated/refunded. |
| `seller:earned:{payee}` | liability | Allocated to seller before D3 eligibility/transfer discharge. |
| `seller:available:{payee}` | liability | Eligible for D3 transfer while still an Ever Now payable under the approved model. |
| `seller:payout_pending:{payee}` | liability or memorandum per OQ-PR-05 | Provider payout reservation; never a second discharge. |
| `refunds:pending:{payer}` | liability | Provider accepted refund; not settled/failed. |
| `refunds:alternative_due:{payer}` | liability | Card refund failed but D1 buyer reimbursement remains due through an authorized alternative/bank-push operation. |
| `provider:available`, `provider:pending_outbound`, `provider:reserved` | posting asset children of `rail:platform` | Provider-inspected balance positions; customer status cannot infer them and one provider fact posts to exactly one transition among them. |
| `seller:receivable:{payee}` | asset, only if OQ-PR-13/ToS authorizes | Recoverable post-payout seller clawback; never fabricated. |
| `provider:fees`, `provider:reserves`, `provider:adjustments` | expense/asset/contra per approved chart | Provider balance movements reconciled separately. |
| `ever_now:unrecoverable_loss` | expense | Approved D72 P&L for value Ever Now cannot recover. |
| fee/tax accounts | revenue/liability | Versioned policy results; a full no-show refund reverses the Ever Now fee. |

Required lifecycle mappings, finalized only after OQ-PR-05/OQ-PR-13 approval:

1. capture records the exact provider posting child under `rail:platform` against buyer payable;
   settle allocates buyer payable to seller
   earned + Ever Now fee; eligibility moves seller earned to seller available;
2. transfer reduces the exact provider posting child and either discharges seller payable into an off-balance seller-
   owned connected position or reclassifies to an approved Ever Now-controlled connected asset while
   retaining the payable;
3. payout moves connected seller balance to bank and never discharges the same payable a second time;
4. refund before settle reclassifies buyer payable to refund pending; refund after settle reverses
   seller allocation plus Ever Now fee into refund pending, sourcing already-transferred value only from
   verified reversal, authorized receivable/future offset or Ever Now loss;
5. each refund-related provider balance transaction applies once when its authoritative fact arrives;
   customer settlement changes reimbursement/liability state but changes a provider asset only when
   that settlement brings a new verified provider balance fact. Failed card refund
   restores only provider asset actually returned, keeps seller/fee reversals, moves the buyer debt
   to `refunds:alternative_due`, and closes only through a linked authorized bank-push operation;
6. refund/dispute/chargeback/alternative-refund allocations share the capture reimbursement budget
   through reserved/provisional/settled/released/reversed states. A provider double principal debit
   preserves both external facts and records the excess receivable/loss without a second buyer credit;
7. ordinary gateway/standard payout/refund costs post to Ever Now expense. Only elected Instant Payout
   posts the versioned 1.5% seller-paid fee; buyer/seller commissions use ceiling rounding.

Required invariants:

1. every entry sums to zero in one currency;
2. rail asset postings require rail + entity + currency + position;
3. cumulative release/capture/refund/transfer/payout never exceeds its verified source;
4. one provider-confirmed transition maps to one ledger reference containing operation id + fact
   version; exact replay returns existing entry;
5. balances reconcile per position; no blended rail account is accepted as launch evidence;
6. seller entitlement is discharged exactly once at the OQ-PR-05-approved legal ownership event;
   transfer and payout can never both discharge it;
7. refund settlement reduces a provider asset only for a new verified provider balance fact not
   already posted at pending initiation; `refunds:issued` may exist only as an audit/memorandum fact,
   never as a permanent unpaid liability;
8. unresolved legacy rows are excluded/labeled in provider reconciliation rather than treated live;
9. every child operation's allocation rows sum exactly to its amount and cumulative source use never
   exceeds the verified fact; batched payout/refund/reversal never infers FIFO;
10. provider-initiated fees/reserves/adjustments/disputes apply from a verified observation once,
     never from a fabricated authenticated operation.
11. active/settled customer principal across card refund/dispute/chargeback/alternative refund never
    exceeds captured buyer total; released/reversed capacity is reusable only after a verified state
    transition, while external double principal debit remains a distinct provider fact and break;
12. free pre-start cancellation always preserves full buyer reimbursement; seller recovery under
    OQ-PR-14 is separate and cannot gate buyer status;
13. week/month transfer tranches allocate explicitly to one week or weekly month periods, and a
    no-show refunds every undisbursed source without FIFO inference;
14. the model introduces no year-specific enum, table, route or migration under D15/D19/D53;
15. while OQ-PR-15 is open, 15m/30m capture and settle the fixed whole-period amount; usage timing
    does not create prorated settlement or an unused-remainder asset/liability.

## 14. Migration

1. Add rail-neutral operation/reconciliation tables and constraints.
2. Add provider-specific opaque binding tables in the provider plugin migration set where needed.
3. Add new ledger position accounts/dimensions without dropping/renaming old history.
4. Produce a deterministic legacy report: simulated, externally proven, unresolved.
5. Do not backfill provider refs/states from current ledger/domain strings.
6. Migrate one domain producer at a time through compatibility adapters; old routes remain.
7. After all producers use operations, old final-looking command handling remains gated/diagnostic
   for the approved compatibility interval; it is not deleted by this feature.
8. Empty, previous-release, rerun, restart and rollback/read-compatibility fixtures are
    mandatory.
9. Create the ledger-owned PostgreSQL schema/role/grants additively. The application role may invoke
   only approved ledger functions/statements; direct unauthorized writes fail in a bypass control.
10. Resolve exactly `DATABASE_URL` and `LEDGER_DATABASE_URL`: canonical-equal targets share one pool/
    transaction; unequal targets refuse boot before operation/provider work until an approved atomic
    split-write protocol exists.

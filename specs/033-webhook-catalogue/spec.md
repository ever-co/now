# Feature 033: The webhook event catalogue for sellers and seller workspaces

**Status**: Approved. The minute-pool fields (D123) are specified nullable here and are filled by Feature 039.

**Rulings** ([register](../../docs/decisions/rulings.md)): **D119** — Ever Ops consumes **Ever Now's real event names** (`time.slot_won` with
`sale_type`, `time.slot_ended`, `time.slot_cancelled`, `escrow.disputed`, `escrow.resolved`, `money.refund_*`),
and this feature adds `time.slot_started`, `listing.updated`, `trial.applied`, `trial.approved` and an outbound
`payout.paid`. Operated profiles have a scheduled start (D120 §6), and each Ever Ops instance has its own
workspace and endpoint (D120).

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **OPEN** (settled by the stated default unless decided otherwise).

## Problem statement

Ever Ops (and any integrator) has to learn, reliably and without polling, that a profile it operates was
bought, started, ended, cancelled, disputed, refunded, re-priced or paid out, and must be able to tell one
fact from a re-delivery of the same fact. In the code:

- **Outbound webhooks exist** (spec 020 US3, `crates/plugins/webhooks/`): `p_webhooks.endpoint
  (account_id NOT NULL, url, secret whsec_…, event_types[] — empty = all, disabled_at, since_outbox_id)`;
  `p_webhooks.delivery` unique on `(endpoint_id, outbox_id)`; routes `GET/POST /v1/my/webhooks`,
  `POST /v1/my/webhooks/{id}/disable` (an API key is refused, `refuse_key`); replay
  `GET /v1/events?after=<outbox id>` (`crates/api/src/webhook_desk.rs`). CONFIRMED.
- **Signing is Standard Webhooks** (`src/sign.rs`): `webhook-id` = the **delivery** id, `webhook-timestamp`
  (seconds), `webhook-signature: v1,<base64 HMAC-SHA256("{id}.{timestamp}.{body}")>`, 5-minute tolerance,
  re-signed on every attempt; vectors in `contracts/developer/sdk-conformance.json`, verified by
  `packages/runtime/api-client` and by `apps/web/e2e/webhooks.spec.ts`. Body `{type, timestamp, data}`
  (`crates/worker/src/lib.rs` `send_webhook`). CONFIRMED.
- **Retries** (`src/ladder.rs`): eight attempts spaced 0 s, 5 s, 5 min, 30 min, 2 h, 5 h, 10 h, 24 h after
  the previous one; an endpoint is disabled after 5 consecutive given-up deliveries, never deleted.
  CONFIRMED.
- **Tenancy** (`store::owned_topics`): an endpoint receives `account/{id}`, `money/{id}` and
  `seller/{handle}` of its own account only. CONFIRMED.
- **The outbox** (`ever_now_outbox`): ULID `id` ("the idempotency key every consumer dedupes on"), per-topic
  gapless `seq`. The public SSE wire carries only the fields `PublicProjection::ever_now_defaults`
  (`crates/realtime/src/public.rs`) allowlists per event type; coverage is enforced by
  `crates/integration-tests/tests/public_projection_coverage.rs`. CONFIRMED.
- **Events as emitted** (`crates/plugins/auction/src/engine.rs`, `service.rs`, `settlement.rs`):
  - `time.slot_won` on `seller/{handle}` — `{sale, seller, buyer, amount_minor, currency, escrow,
    slot{start,end}}` plus `auction` on an auction close. **No slot id**; `sale` is the capture reference.
  - `time.slot_ended` — `{sale, slot{start,end}, seller, buyer, charged_minor, currency, escrow,
    refusal_closes}`, from the `slot.ended` job at `slot.end`.
  - `time.slot_cancelled` — `{slot, seller, buyer, charged_minor, currency, outcome, movement_key}`.
    (Also for a declined capture — version 2, `why: "capture_declined"`; see FR-011.)
  - `escrow.released`; `escrow.disputed` — `{slot, seller}` only; `escrow.resolved` — `{slot, seller,
    buyer, charged_minor, currency, outcome: released | refunded, …}`.
  - `slot.contact_exchange_ready` — `{slot, seller, buyer, amount_minor, charged_minor, currency, escrow,
    slot_window}`, emitted **once the capture has succeeded at the rail** (`settlement_pass`), which is
    D86's gate for disclosing the buyer's e-mail.
  - `feedback.revealed`, `rank.claimed`, `auction.*`.
  - `money.refund_started` / `_settled` / `_failed` (`crates/worker/src/refund_events.rs`) —
    `{movement_key, payer, amount_minor, currency}` on **`money/{payer}` only**: a seller's endpoint never
    receives a refund today. CONFIRMED.
- **No outbound payout event.** Stripe's `payout.paid` is handled inbound only
  (`crates/plugins/payments-stripe/src/webhook.rs`); the ledger knows `money.transferred` (Ever Now → the
  seller's connected account) and `money.paid_out` (connected account → bank). CONFIRMED.

## Scope and ownership

### Owned by Feature 033

- The **catalogue**: every event type an endpoint can receive, its topic, its payload schema and version,
  its public allowlist, and its JSON Schema.
- The payload extensions of the existing events and the new events `time.slot_started`, `listing.updated`
  and `payout.paid` (built here), and the schemas of `trial.applied`, `trial.approved`, `trial.declined`,
  `trial.expired` (emitted by Feature 040).
- The seller-side copy of the refund lifecycle.
- The envelope's `id`, `schema_version`, the `workspace/{id}` topic and its routing.

### Imported ownership

- **Feature 034** owns the workspace, the workspace credential, workspace endpoint registration
  (`/v1/seller-workspace/webhooks`) and the read-back routes (`GET /v1/seller-workspace/slots/{id}`,
  `/payouts`). This feature routes events to the workspace topic and defines what the read-back confirms.
- **Feature 040** emits the trial events and the `trial` sale type; **Feature 039** fills the pool fields and
  publishes `payout.paid` lines of kind `usage`; **Feature 037** fills `block_hours`, `list_price_minor`,
  `discount_bps` and `billing_mode`.
- **Features 030 / 031** supply `kind: team`, `members[]`, `managed_by`, `ever_ops_link`.
- **Spec 020** keeps signing, the ladder and the replay route; nothing in them changes.

### Out of scope

- New transports (no queue, no streaming API); any change to signing or retries.
- Delivering anything on the public SSE wire that it does not carry today, except what FR-021 allowlists.

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| D13 | Transactional outbox; an event exists only if its change committed | Every new event is written in the transaction of its change | Cites |
| D86 | The buyer's e-mail is revealed to the seller at settlement — the capture, not the payout | **No e-mail in `time.slot_won`**; the contact arrives through the read-back once `slot.contact_exchange_ready` has fired | Cites (see Design choices) |
| D89 | No metered settlement; the block is the unit; `pricing_mode` withdrawn | No `pricing_mode` field; a `settlement: block \| pool` field, `pool` once Feature 039 is built (D123) | Cites |
| D115 | Buyer fee quoted and frozen at checkout; seller fee fixed at each settlement | `buyer_fee_minor` at sale; `seller_fee_minor` / `net_minor` null until settlement | Cites |
| D72 2.4, 2.6 | Currency stored everywhere; fees round up on both sides | Every money field is minor units with its currency | Cites |
| D30 | No rail ids on the wire | No `pi_` / `re_` / `acct_` / `tr_` ids in any payload | Cites |
| D74 §2.14 | No account ULID on a public topic | New fields stay off the public allowlist unless public by nature | Cites |
| D66 | Platform entity on every money row | `payout.paid` carries `platform_entity` | Cites |
| `crates/worker/src/refund_events.rs` (as built) | Refund events name the movement; readers read its position | Refund copies carry `movement_key` | Cites the built rule (no ruling) |
| D119, D120 §6, D120 | See header | Implemented here | PRODUCT LAW (D119) |
| D123 | Minute pool, per-report settlement | Pool fields specified, nullable until Feature 039 | Confirmed on its default (D123) |

## The catalogue (D119 mapping, corrected against the code)

| Ever Ops needs | Event | State | Topic(s) | Notes |
|---|---|---|---|---|
| a purchase (auction, buy-now, paid trial) | `time.slot_won` v2 + `sale_type` | exists; payload extended | `seller/{handle}` | `slot_id` added |
| the buyer's contact for the activation e-mail | `slot.contact_exchange_ready` v2 | exists; **added to the catalogue** | `seller/{handle}` | the D86 moment; read back the contact |
| the slot starts | `time.slot_started` v1 | **new** (`slot.started` job at `slot.start`) | `seller/{handle}` | not for a cancelled slot |
| the slot ends | `time.slot_ended` v2 | exists; `slot_id` added | `seller/{handle}` | |
| cancelled before start | `time.slot_cancelled` v2 | exists; renamed field kept, `slot_id` added | `seller/{handle}` | |
| dispute opened / closed | `escrow.disputed` v2 / `escrow.resolved` v2 | exist; `escrow.disputed` gains `buyer`, `slot_id`, `sale`, `charged_minor`, `currency` | `seller/{handle}` | |
| escrow released | `escrow.released` v2 | exists | `seller/{handle}` | |
| refund lifecycle | `money.refund_started` / `_settled` / `_failed` v2 | exist; **seller copy added** for refunds of a sold slot | `money/{payer}` (unchanged) + `seller/{handle}` | outbid refunds are not copied |
| a listing changed | `listing.updated` v1 | **new** | `seller/{handle}` | full listing state, not a diff |
| a trial application / approval / decline / expiry | `trial.applied` / `trial.approved` / `trial.declined` / `trial.expired` v1 | **schemas here**, emitted by Feature 040 | `seller/{handle}` | `declined` / `expired` proposed beyond D119 |
| reviews revealed | `feedback.revealed` v2 | exists | `seller/{handle}` | |
| Ever Now paid the seller of record | `payout.paid` v1 | **new, outbound** | `money/{payee account}` and, for a workspace payee, `workspace/{id}` | not Stripe's bank payout |

A refused money-back request moves no money and emits nothing.

## User scenarios and acceptance

### User Story 1 — Ever Ops learns of a sale exactly once (Priority: P1)

**Acceptance scenarios**:

1. **Given** an operated profile, **When** it is sold by buy-now, by an auction close and (after Feature 040) as a
   paid trial, **Then** each sale publishes exactly one `time.slot_won` v2 with the right `sale_type`,
   `slot_id`, `kind`, `scheduled_start` and the `managed_by` / `ever_ops_link` / `workspace_id` of the
   profile, and validates against `time.slot_won.v2.schema.json`.
2. **Given** a delivery that fails and is retried, **Then** every attempt carries the same `webhook-id`
   (the delivery) and the same body `id` (the outbox row); **Given** the same event read through
   `/v1/events`, **Then** it carries the same body `id`, so a consumer that dedupes on `id` acts once.
3. **Given** the capture succeeds, **Then** `slot.contact_exchange_ready` v2 arrives with `slot_id`, and
   the workspace read-back (Feature 034) returns the buyer's contact from then on — and not before
   (control: the read-back before the exchange has no contact).

### User Story 2 — A workspace endpoint hears all its accounts and nobody else's (Priority: P1)

**Acceptance scenarios**:

1. **Given** workspace A with 30 accounts and workspace B with 2, **When** each account sells once,
   **Then** A's endpoint receives exactly A's 30 `time.slot_won` deliveries and none of B's (tenancy test
   with a deliberately dirty control that adds B's handle to A's topic list and must fail).
2. **Given** `/v1/events` called with A's workspace credential, **Then** it pages A's topics only, with
   the same cursor semantics as today.

### User Story 3 — The seller learns of refunds (Priority: P1)

**Acceptance scenarios**:

1. **Given** a sold slot cancelled before start (D74 2.10) or refunded by an upheld dispute, **Then**
   `money.refund_started` and `money.refund_settled` reach the seller's (and workspace's) endpoint with
   `slot_id`, `sale` and `reason`, and the buyer's own endpoint still receives its copy.
2. **Given** an outbid bid refunded, **Then** no seller copy is published (control: the buyer's copy is).
3. **Given** both copies of one refund, **Then** the buyer receives exactly one refund e-mail (the notify
   fan-out treats both rows as one fact by `movement_key`).

### User Story 4 — Ever Ops mirrors listing changes (Priority: P2)

**Acceptance scenarios**:

1. **Given** a listing write (console, workspace API, pause, floor reset, or the D9 ratchet at an auction
   close), **Then** exactly one `listing.updated` per committed change carries the full listing as held,
   the changed attribute names and the `source`.
2. **Given** a re-save that changes nothing, **Then** no event (control: a one-field change emits one).

### User Story 5 — The seller of record sees its payouts (Priority: P2)

**Acceptance scenarios**:

1. **Given** a transfer to the payee's connected account succeeds, **Then** `payout.paid` carries
   `payout_id`, the amount, `platform_entity`, `paid_at` and one line per slot, and the lines sum to the
   amount (to the cent).
2. **Given** the same payee receives for 30 accounts of a workspace, **Then** the event reaches the
   workspace topic once per transfer.

### User Story 6 — Off-the-shelf verification (Priority: P1)

1. **Given** any delivery, **Then** an off-the-shelf Standard Webhooks library verifies it (the existing
   e2e verification extended with a v2 vector in `contracts/developer/sdk-conformance.json`).

### Edge cases

- **Endpoint filters**: `event_types` filters by type as today; new types are delivered to endpoints with
  an empty filter (empty = all) from the moment they ship — announced in the changelog, because an
  integrator who chose "all" chose new types too.
- **A slot sold before this feature ships**: earlier outbox rows are not rewritten; replay returns them in
  their v1 shape with no `schema_version` (consumers treat a missing version as 1).
- **A team sale**: `kind: team`, `team_id` = the team handle, `members[]` from Feature 030 at sale time.
- **A sale with no workspace**: `workspace_id: null`, `first_purchase: null`.
- **Clock skew**: `timestamp` in the body is the outbox `created_at`, unchanged by retries.

## Functional requirements

### Envelope and versioning

- **FR-001** The delivered body MUST become `{id, type, timestamp, data}` where `id` is the outbox row's
  ULID; `webhook-id` stays the delivery id. The same `id` MUST appear in `/v1/events` items.
- **FR-002** Every catalogued event's `data` MUST carry `schema_version` (integer). Within a version only
  additive changes are allowed; a removal or a meaning change is a new version, published beside the old
  one for at least 90 days with both delivered to endpoints that pinned the old one (an endpoint MAY pin a
  version per type; the default is the latest).
  *Built in phase B as follows, on the documented defaults:* both versions are LIVE for the
  90 days — a pinned endpoint is posted its pinned version INSTEAD of the current one, every other endpoint the
  current one — rather than both posted to the pinned endpoint: the two bodies would share one `id`, and a
  receiver deduping on it (FR-001) would act on whichever arrived first. The version a delivery is posted
  at is decided when the fan-out addresses it and is stored on the delivery, so retries stay byte-identical
  even across a pin change; the 90 days run from the first row of a newer version the fan-out addressed, not
  from a date in the code; `/v1/events` replays the current version.
  A version can add a RECIPIENT as well as fields — the refund events reach the
  seller from version 2 (FR-013), and version 1 names only the payer and the sum. While an endpoint's pin
  to version 1 of a refund type holds, the seller's copy (`seller/{handle}`) is withheld from it at the
  fan-out and counted as filtered (`pins::SELLER_COPIES_SINCE`, `pins::withholds`), and the endpoint's
  mark moves past it so no pass reads it again; the payer's copy is posted as before, at version 1, and
  once the pin lapses the seller's copy is posted as written. `/v1/events` replays every event at its
  current version whatever the pins — the place a withheld copy can still be read — and `/docs/api` says
  both.
- **FR-003** One **event registry** in code MUST list, per event type: topic families, current schema
  version, schema file, and its `PublicProjection` entry; a test MUST fail when an event type is written to
  the outbox on an endpoint-ownable topic without a registry entry and schema (completeness, with a dirty
  fixture that writes an unregistered type).
- **FR-004** JSON Schemas (2020-12) MUST live under `contracts/events/<type>.v<n>.schema.json` and be
  referenced from the OpenAPI document's `webhooks` object at `/v1/openapi.json`; recorded fixtures for
  every event live under `contracts/events/fixtures/` and validate in CI. Ever Ops copies the same fixtures
  (contract test in both repositories).

### `time.slot_won` v2

- **FR-005** `time.slot_won` MUST keep every v1 field and add: `schema_version: 2`, `slot_id`
  (`p_auction.slot.id`), `sale_type` (`auction | buy_now | trial`), `seller_handle`, `workspace_id |
  null`, `buyer_handle | null` (only when the buyer has one, D86 §3), `kind` (`human | agent | team`,
  the seller's effective kind at sale), `price` `{amount_minor, buyer_fee_minor, total_charge_minor,
  seller_fee_minor | null, net_minor | null, list_price_minor | null, discount_bps | null, currency}`,
  `settlement` (`block`, or `pool` once Feature 039 exists), `block_hours | null`, `pool_id | null`,
  `pool_minutes | null`, `scheduled_start` (= `slot.start` today; the operator-slot start under Feature
  034), `starts_kind` (`auction_slot | operator_slot | instant`), `expires_at | null`,
  `first_purchase | null`, `managed_by | null`, `provider_ref | null`, `ever_ops_link | null`,
  `team_id | null`, `members[]` (`{handle | null, kind, operated | null, role | null}`),
  `billing_mode | null`, `engagement_ref | null`, `trial_application_id | null`, `risk | null`.
- **FR-006** `seller_fee_minor` and `net_minor` MUST be `null` at sale when the settlement has not
  happened (escrowed sales) — D115 fixes the seller fee at settlement — and are reported on the settlement
  and payout lines instead. `buyer_fee_minor` is the fee frozen at checkout (D115).
- **FR-007** `time.slot_won` MUST NOT carry the buyer's e-mail, name or company (D86's gate is the capture,
  `slot.contact_exchange_ready`); `buyer` (the account id) stays, as in v1.
- **FR-008** `risk` MUST be `null` except on `sale_type = trial`, where Feature 040 fills it
  (`{radar_outcome, card_country, card_fingerprint_hash}` — the peppered instrument digest, never a rail
  fingerprint, D30). This feature publishes its schema only.
- **FR-009** (PROPOSED) A checkout intent MAY carry an opaque `ref` (≤ 64 chars, `[A-Za-z0-9-]`) from a
  "buy more on Ever Now" link; it is stored on the intent and copied to `engagement_ref`. It is never
  rendered and never authorises anything.
  *Built in phase B:* the `ref` is part of the request's fingerprint.
  A buy-now's sale is written by the booking, which copies the `ref`; a bid only LEADS at booking and
  its sale is written by the close, later, from the round — which now finds the winning request's key
  from the round's leader money reference (`engine::bid_key_of`) and copies the `ref` of the booked bid
  checkout filed under that key by the winner on that seller (`sale_facts::fill`). A
  bid placed straight on the API has no checkout and keeps `null`.

### Other existing events

- **FR-010** `slot.contact_exchange_ready` v2 MUST add `schema_version` and `slot_id` (equal to today's
  `slot`), and nothing personal: the contact is read back (Feature 034), never written into the outbox.
- **FR-011** `time.slot_ended`, `time.slot_cancelled`, `escrow.released`, `escrow.disputed`,
  `escrow.resolved` and `feedback.revealed` MUST add `schema_version` and `slot_id`; `escrow.disputed` MUST
  add `buyer`, `sale`, `charged_minor`, `currency`. Existing fields are kept with their meaning.
  *Additive within version 2:* `escrow.disputed` and `escrow.resolved` carry `slot_window` (`{start, end}`), which
  is how the mails about a refusal name the booking.
  A
  sale whose capture the rail declined or failed for good publishes `time.slot_cancelled` version 2 with
  `outcome: "cancelled"` and the additive `why: "capture_declined"`, and `movement_key` naming the capture
  (the buyer's own cancellation carries `why: "buyer_cancelled"` and names its refund). It is written by the
  block's `slot.ended` job — the one place that fires exactly once per sale — in place of `time.slot_ended`,
  and as soon as the decline is known (the rail dispatcher pulls that job forward in the transaction that
  records the decline); the slot's release state becomes the terminal `void` in the same transaction, so the
  buyer's confirm, refuse and cancel are refused with a sentence, the silence release answers "never", and
  no `escrow.released` and no ledger row is ever written for a block nobody paid for. A PARKED capture is
  not a decline: its outcome is unknown and money may have moved, so nothing terminal is decided on it — the
  end, the start, the release and the transfer ask again (hourly) until a person reconciles the call
  (`ever-now-admin reconcile-capture`, which also reverses a decline's ledger entries). A capture that lands
  after the refusal window would have closed REOPENS it from that moment, so the end never
  announces a deadline already past and the release never follows a silence nobody was offered. A voided
  block's `settled_at` is cleared: it is not sold time, a buyer, or GMV anywhere. The ruling's `capture_declined` rides `why` rather than widening `outcome`: version 1
  pins `outcome` to `cancelled`, and FR-002 requires every version 2 body to read unchanged against
  version 1 (`contracts/events/validate-events.cjs` refuses a v2 fixture v1 rejects). A `time.slot_ended`
  for a captured block is published however late its job runs; one whose capture has not answered by the
  refusal window's close is told neither.
  Both bodies carry the additive `slot_window` (`{start, end}`), the booked block as the store has it, so a
  subscriber can name the hour that will not happen without a second read.
- **FR-012** `time.slot_started` (new) MUST be published by a `slot.started` job due at `slot.start`,
  carrying `{schema_version, slot_id, sale, seller, seller_handle, buyer, slot{start,end},
  scheduled_start, workspace_id | null, managed_by | null}`; a slot cancelled before its start publishes
  no `time.slot_started` (the job checks the slot's state in its own transaction).

### Refunds

- **FR-013** For a refund whose originating money command names a sold slot (cancellation, an escrow
  refusal refund, an upheld dispute, and later Feature 039 pool refunds), the worker MUST publish, in the same
  transaction as the payer's copy, a seller copy of the same type on `seller/{handle}`:
  `{schema_version, movement_key, slot_id, sale, seller, buyer, amount_minor, currency, reason
  (cancellation | refusal | dispute_upheld | money_back), minutes_refunded | null}`. Refunds of bids that
  never became a sale are not copied.
  Which refund events are published follows what the rail ANSWERED: pending →
  `money.refund_started` (the rail's later fact resolves it); settled at once → `money.refund_started`
  then `money.refund_settled`; failed at once → `money.refund_failed` only, because the money never left
  and `refund_started` is what mails the buyer "on its way". A terminal answer claims the movement's
  resolution in the transaction that posts its ledger outcome, so the rail's later webhook for the same
  fact resolves as a replay and publishes nothing.
- **FR-014** The notify fan-out MUST treat the payer copy and the seller copy of one refund as one fact
  (dedupe on `movement_key` and type) so the buyer gets one e-mail.

### New events

- **FR-015** `listing.updated` MUST be published once per transaction that changes a listing's stored
  attributes, carrying `{schema_version, seller, seller_handle, workspace_id | null, listing (the full
  public listing as held: block, floor or list price, currency, lead, escrow, paused, concurrency, and the
  Feature 037 / Feature 034 attributes when they exist), changed[], source (console | workspace_api | engine),
  version, updated_at}`. A write that changes nothing publishes nothing.
  *Built in phase B:* `version` is Feature 034's listing digest (FR-020 there), the value
  the workspace read-back serves and `If-Match` compares, so an event and a read can be compared; the
  listing is `{block_nanos, floor_minor, currency, pending_floor_minor, lead_offset_nanos, escrow,
  paused, start_rule}` in the public profile's units. No concurrency attribute exists yet.
  *Additive, with spec 046 FR-012:* for a seller on a provider's public page the same event is also written on
  `provider/{handle}`, which only the open page follows. No webhook family or read-back covers that topic, so an
  integrator still receives each change once.
- **FR-016** `payout.paid` MUST be published when a transfer to the payee's connected account succeeds at
  the rail (the `money.transferred` movement), carrying `{schema_version, payout_id, platform_entity,
  payee_account, workspace_id | null, amount_minor, currency, paid_at, lines: [{slot_id, sale, kind
  (sale | trial_fee | usage | adjustment | refund_clawback), minutes | null, amount_minor}]}`; the lines
  MUST sum to `amount_minor`. Under today's block sales (D89) every transfer has one `sale` line. It is not
  Stripe's bank payout (`money.paid_out`), and its documentation says so.
  *Built in phase B:* `payout_id` is the `money.transferred` ledger entry's id — the `id`
  `GET /v1/seller-workspace/payouts` lists the transfer under — and `payee_account` the account whose
  `seller:{handle}` position the transfer discharged. For an account a workspace owns it is published on
  `workspace/{id}` INSTEAD of `money/{payee}`: that account has no endpoint of its own (FR-019), its money
  topic is heard only by its workspace's endpoints, which also own the workspace topic, so both rows would
  post every workspace endpoint each transfer twice under two event ids.
  *Not covered yet, and documented on `/docs/api`:* (a) a transfer whose rail call
  PARKED and is resolved later publishes no `payout.paid` — there is no reconcile path for a parked
  transfer to publish it from (`ever-now-admin reconcile-capture` resolves captures only), so the event
  belongs on that path when it is built; (b) a transfer the rail REVERSES after accepting it publishes
  nothing that takes the payout back — the rail contract has no transfer-reversal fact and nothing books
  one. Both are follow-ups.
- **FR-017** Trial events (`trial.applied`, `trial.approved`, `trial.declined`, `trial.expired`) MUST have
  their v1 schemas published by this feature (fields: `application_id, status, seller_handle,
  workspace_id, provider_ref, ever_ops_link, kind (agent | team), requested_members[], buyer, work_email,
  company, company_key, website, repo_urls[], tools[], what_they_want_to_do (≤ 2000), proposed_start,
  scheduled_start (approved only), fee {amount_minor, currency} (approved only), pay_by, decided_by
  (console | workspace_api), reason, risk | null, created_at`); emission is Feature 040's. `buyer_email` is not in
  the trial schemas: `work_email` is the applicant's own entry on the application, given to the seller by
  the act of applying.
  *Built in phase B:* `kind` is `human | agent | team` (or null for a seller nobody has
  described), because Feature 040 lets a person offer a trial (OP-040-6); `hours | null` is added beside
  `fee`, in Feature 042's trial terms, so an operator can hold the right length of window.

### Topics and tenancy

- **FR-018** A new topic family `workspace/{id}` MUST exist. A workspace endpoint's owned topics MUST be
  `workspace/{id}` plus `account/{id}`, `money/{id}` and `seller/{handle}` of every account whose
  `workspace_id` is that workspace, resolved at fan-out time (an account moved out stops receiving at once).
- **FR-019** An account endpoint's owned topics stay as today; a workspace-owned account has no account
  endpoints of its own (it cannot sign in; Feature 034).
- **FR-020** `/v1/events` MUST accept a workspace credential and page that workspace's topics with today's
  cursor rules.
- **FR-021** Every new event type and every new field MUST be classified in
  `PublicProjection::ever_now_defaults`: `time.slot_started`, the trial events, the refund seller copies and
  `payout.paid` with an **empty** allowlist; `listing.updated` with its public attributes only
  (`seller`, `listing.*` public fields, `changed`); the v2 additions to `time.slot_won` stay off its
  allowlist except `sale_type`, `kind` and `scheduled_start`. The coverage test enforces it.

## Key entities

- **Catalogued event** — type, version, topic families, schema, public allowlist.
- **Delivery** — unchanged (`p_webhooks.delivery`).
- **Workspace topic** — `workspace/{id}`, owned by a workspace endpoint.

## Success criteria

- **SC-001** Every event an endpoint can receive validates against its published schema (property test
  over the fake-rail E2E suite), and Ever Ops's recorded fixtures parse.
- **SC-002** Tenancy: zero cross-workspace deliveries in the suite, with a dirty control that fails.
- **SC-003** A buyer never receives two e-mails for one refund.
- **SC-004** `payout.paid` lines reconcile with the ledger's transfers to the cent.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | Every catalogued event validates against its schema | A fixture with a missing required field fails validation |
| A2 | Buy-now, auction close (and Feature 040 trial) each publish one `time.slot_won` v2 with `slot_id`, `sale_type`, `scheduled_start` | A second sale of the same idempotency key publishes nothing new |
| A3 | Re-delivery keeps `webhook-id` and body `id`; `/v1/events` shows the same `id` | Two different events never share an `id` |
| A4 | Workspace endpoint gets all its accounts' events, none of another workspace's | Dirty topic list including a foreign handle makes the test fail |
| A5 | Refund of a sold slot reaches the seller endpoint with `slot_id`; buyer copy still delivered | Outbid refund produces no seller copy |
| A6 | `payout.paid` lines sum to the amount and name `slot_id`s | A line-dropping fixture fails the sum check |
| A7 | Signature verifies with an off-the-shelf Standard Webhooks library | A tampered body fails verification |
| A8 | `time.slot_won` contains no buyer e-mail; the read-back has it only after `slot.contact_exchange_ready` | Read-back before the exchange has none |
| A9 | Unregistered event type on an ownable topic fails the registry test | Registered type passes |

## Plugin surface

- **Webhooks plugin**: envelope `id`, `owned_topics` for workspaces, version pinning.
- **Auction plugin**: payload extensions, the `slot.started` job.
- **Worker**: refund seller copies, `payout.paid` on transfer success.
- **Realtime**: `PublicProjection` entries.
- **Notify plugin**: dedupe of refund copies.
- **API**: `/v1/events` workspace scope, OpenAPI `webhooks`, checkout `ref`.
- **Contracts**: `contracts/events/*` schemas and fixtures; SDK conformance vector.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-033-1 | `trial.declined` and `trial.expired` go beyond D119 | Included (Ever Ops must release a held operator slot) |
| OP-033-2 | Seller refund copies for every seller or only Ever Ops-operated profiles | Every seller: a seller's endpoint missing its refunds is a gap for everyone |
| OP-033-3 | Outbound `payout.paid` shares a name with Stripe's inbound bank-payout event | Keep D119's name; document the difference (FR-016) |
| OP-033-4 | How long an old schema version is delivered after a new one | 90 days |

## Design choices

1. **No `buyer_email` (nor name, company) in `time.slot_won`.** D86 as built discloses the buyer's e-mail
   only after the capture succeeds (`settlement_pass` → `contact_exchanged_at`), and `time.slot_won` fires
   at sale, before a hold-lane capture has succeeded. Ever Ops sends the activation e-mail on
   `slot.contact_exchange_ready` and reads the contact back; e-mail never lands in `ever_now_outbox`, which
   `/v1/events` replays for as long as rows are kept.
2. **No `pricing_mode`.** D89 rules it out ("There is no `pricing_mode`. Every sale is a block sale"). The
   payload carries `settlement: block | pool`, where `pool` exists once Feature 039 is built (D123).
3. **`seller_fee_minor` and `net_minor` nullable at sale.** D115 fixes the seller fee at each
   settlement by the settlement month, so neither is known at sale.
4. **Refund copies for every seller** (OP-033-2), not only Ever Ops-operated profiles, and never for outbid refunds.
5. **`payout.paid` on `money/{payee}` + `workspace/{id}`**, not on `seller/{handle}`: one transfer can pay
   many sellers, and money facts live on money topics.
6. `slot.contact_exchange_ready` is in the catalogue: it is the event the activation e-mail waits on (choice 1).

## Assumptions and dependencies

- Depends on Features 030 and 031 for team and badge fields and on Feature 034
  for the workspace topic's population; everything else ships without them, with those fields `null`.

# Data Model: Assistant, Conversations and Gateway

## Conversation

| Field | Shape | Invariant |
|---|---|---|
| `id` | opaque ULID/UUID | non-sequential public representation |
| `scope_kind` | `account` | immutable. *Withdrawn (D105): the `assistant_guest` value.* |
| `scope_id` | internal FK/digest | exactly one scope; never returned for another scope |
| `status` | `active \| archived \| deleting \| deleted` | deleted is irreversible to callers |
| `title` | nullable bounded text | user/derived label, not context authority |
| `next_sequence` | bigint | atomically allocated, monotonic per conversation |
| `history_available` | boolean | `false` for every conversation while OG021-03 has no artifact: the assistant keeps current-session context only (FR031, D107 "History still cannot ship"). `true` only once history may ship. |
| `retention_policy_ref` | nullable Feature 012 version+digest | `null` exactly when `history_available` is `false`, which is the fail-closed state the contract accepts today; required when account history is enabled. *Withdrawn (D105): the null current-visit case of the dropped design.* History stays disabled until OG021-03's artifact exists. The contract carries only the Feature 012 reference shape; a reference naming D107's path and SHA-256 is added to it only if proposal P-021-01 is approved. |
| `created_at/updated_at` | UTC timestamps | cursor uses `(updated_at,id)` |
| `deleted_at` | nullable UTC | set before async deletion work |

Unique/index: `(scope_kind, scope_id, updated_at DESC, id DESC)`; partial lookup excludes deleted rows. Scope is part of every query predicate.

## Signed-out requests

*Withdrawn (D105): the `AssistantGuestEnvelope` entity — the `__Host-ever_now_assistant_guest`/`ever_now_assistant_guest` carrier, the `x-ever-now-assistant-guest` header and its `token_hash` table.* No entity models a signed-out caller. A request without a Feature 007 session is refused before any assistant lookup.

## Message

| Field | Shape | Invariant |
|---|---|---|
| `conversation_id` | FK | scope checked through parent |
| `sequence` | bigint | unique, strictly increasing |
| `id` | opaque id | immutable |
| `role` | `user \| assistant \| system_notice` | tool/provider roles are separate records |
| `content` | bounded normalized text | no raw HTML |
| `content_digest` | SHA-256 | audit/dedupe, not reversible secret storage |
| `client_idempotency_key` | nullable opaque string | unique per conversation for user sends |
| `via` | `text \| deterministic` | the v1 protocol has no voice value; a voice provenance value is Feature 028's revision (D109) |
| `attachment_ids` | 0–4 opaque Feature 027 upload ids (proposal P-021-15) | user messages only; ids resolve only for the uploading account; never file bytes (D109) |
| `prompt_policy_version` | nullable string | required for assistant model output |
| `retrieval_snapshot_id` | nullable FK | exact citations used |
| `attempt_group_id` | nullable id | provider attempts |
| `created_at` | UTC | immutable |

## RetrievalSource and Snapshot

`RetrievalSource` identifies a canonical Feature 010/012/016/018 projection or repository-controlled document with visibility, canonical URL, source type, trust class and revocation state. `RetrievalSnapshot` freezes owner feature, source version/effective date, digest, as-of time and cited claim ordinal. `Citation` labels each claim as confirmed fact, inference or recommendation. A `grounded` snapshot structurally requires every source state to be `current`; withdrawn/revoked/stale/conflicting sources can support only `cannot_confirm` audit history.

## ToolCall

States: `proposed → validated → running → succeeded|failed|ambiguous|denied`.

Fields include conversation/message ids, exact Feature 020 registry action id/digest, redacted normalized arguments, Feature 011 action id/integer contract version/manifest digest/side-effect class, authority decision reference, exact ActionRun id, model attempt, timestamps and denial/problem code. No credential, frozen principal, legal challenge body or raw private evidence is stored in the trace projection.

## ActionPreview

| Field | Invariant |
|---|---|
| opaque `id` | unguessable; never model-chosen |
| scope/conversation/message/action ids | all must match the current Feature 007 account caller |
| `action_id`, integer `contract_version`, `manifest_digest` | exact Feature 011 manifest projection |
| `side_effect_class` | constant `non_money_write` |
| input schema/fingerprint digests | server-normalized input, never model prose |
| target binding digest + expected generation | dispatcher commit-time compare |
| policy version id | dispatcher commit-time compare |
| field diff + impacts | server-derived, deterministic |
| reversibility/risk/capability | Feature 011-owned classification; risk class is D108's `normal` or `higher`, judged by the changed fields, and relay messages and reviews are `final` |
| buyer-pay quote | canonical Feature 010 quote reference plus when it applies, required when the floor or the paid-after-work switch changes (D108 binding constraint 3) |
| expiry | bounded, operator-configured |
| `consumed_at` + `confirmed_action_run_id` | at-most-once; no local receipt shape |

States: `prepared → confirmed|expired|superseded|denied`; `confirmed` requires the exact Feature 011 `action_run_id`. Confirmation is an empty-form web activation and the F011 dispatcher owns every outcome/problem/legal challenge.

## Money handoff absence

There is no F021 money-handoff entity, table, intent id or lifecycle. `DEP021-010-01` is open because the pinned Feature 010 contract has `PaymentOperation` but no reciprocal assistant intent port. A later port must compose exact Feature 010 operation kind, `provider_outcome`, `application_state` and correlation with Feature 011 `ActionRun`; until then HTTP/WS/DB all remain absent.

## ModelAttemptGroup / ModelAttempt

An attempt group represents one assistant response request. It names the conversation it served by opaque id, never by foreign key, so no conversation delete cascades to it and its usage rows can still be found after the chat is purged: whether a chat's delete also removes them is not ruled (D107), and without that id a later "yes" could not be carried out for chats deleted before the ruling. Attempts are ordered and record routing-policy version, requested/served model+provider (the serving host and any reported quantisation, D104), an empty-completion failure outcome, privacy-policy flags, start/end, token usage, provider attempt id, dispatch phase, integer provider-reported cost micros, ISO currency, fixed scale, latency, outcome, retry reason and ambiguity class. Raw prompt/response is absent by default.

## CostReservation

Atomically reserves integer estimated micros against a currency-specific policy bucket before dispatch. *Amended (D106):* buckets are split by purpose (`assistant` only; moderation never reserves here), each reservation counts against the account bucket and the site-wide bucket, the currency is USD, and every reservation records the UTC day it counts against, which late usage never changes. Unique `(attempt_group_id,bucket_id)` rows move `reserved → dispatching → provider_ambiguous|reconciling → closed`, or `reserved → cancelled` before send. Every reconciliation lease has owner, expiry and monotonic generation. `send_started`, `provider_accepted`, `streaming`, `terminal_observed` and `usage_reconciled` survive crashes. Close records integer actual micros and releases the remainder once; cancellation records actual zero. Cross-currency aggregation and floats are forbidden. Budget check/reservation occurs in one serializable/advisory/CAS transaction; expired leases are safely reclaimed.

## WebSocket delivery records

Durable assistant events have `(conversation_id, sequence, type, payload_schema_version, payload_digest)`. Connection ids and acks are ephemeral. Resume asks for `after_sequence`; the server replays authorized durable events in order. Delivery/ack is never a domain commit receipt.

## Voice absence

*Amended (D109).* Feature 021 has no `VoiceDraft`, audio request, transcript provenance, audio deletion receipt or voice table. D109 allows voice messages, and they are Feature 028's, with its own data model and protocol revision; the `SttProvider` placeholder moved there too.

## Export lifecycle

`ConversationExport` is a strict union: `pending` alone has a retry bound; `ready` alone has bounded same-origin URL, expiry, artifact digest, record counts and redaction attestation; `failed` alone has a safe code; `expired` has expiry and no download. Every row binds a Feature 012 policy version/digest and redaction-policy digest. Ready attestation proves zero seeded credential/provider/prompt/private-source canary hits. *Withdrawn (D105): the guest-envelope canary class.*

## Deletion lifecycle

1. Caller reauthorizes and requests delete.
2. Conversation changes to `deleting` and immediately disappears from all reads/streams/context.
3. Feature 012 worker deletes/anonymizes owned content per versioned policy and requests provider deletion where applicable. *Amended (D107):* the live copy is purged before the next backup run (FR110); providers are zero-retention, so there is nothing to delete there; `model_attempt` usage rows are kept until it is decided (FR112).
4. A non-content receipt retains request time, policy version, completion status and audit id.
5. `deleted` is terminal; id reuse is forbidden.

# Data Model: Developer Platform

Domain records remain owned by their feature packages. These records describe developer access, adapter contracts and delivery evidence only.

## ActionTransportProjection

| Field | Meaning |
|---|---|
| `action_id` / `contract_version` | Exact immutable Feature 011 action key |
| `manifest_digest` | Exact Feature 011 normalized manifest digest |
| `side_effect_class` | Verified copy of Feature 011's six-value enum |
| `feature011_action_schema_id` | Pinned Feature 011 manifest schema identity/digest |
| `feature011_action_run_schema_id` | Pinned Feature 011 ActionRun projection identity/digest |
| `rest` / `mcp` / `sdk` / `cli` | Transport name/mode or explicit omission reason only |

Owner feature, handler, authority, schemas, problems, idempotency, continuation, legal, audit, notification, projection and canonicalization are dereferenced from the Feature 011 manifest at the same digest; they are not copied into a Feature 020 writer. Invalid states include duplicate transport identities, mixed action/version/digest generations, any copied side-effect/schema/surface mismatch, or a transport enabled where Feature 011 forbids it.

## ContractBuild

| Field | Meaning |
|---|---|
| `registry_digest` | Digest of normalized Feature 020 transport projection |
| `feature011_registry_digest` | Exact authoritative Feature 011 registry digest |
| `source_sha` | Exact source revision |
| `oas_version` / `mcp_revision` | Pinned protocol revisions |
| `openapi_digest` | Served artifact digest |
| `package_digests` | Per-language generated package digests |
| `tool_catalogue_digest` | Generated MCP catalogue digest |
| `created_at` | Reproducible build metadata policy |

## Credential

| Field | Meaning |
|---|---|
| `credential_id` | Non-secret stable ID |
| `account_id` | Owning account |
| `delegate_id` / `operator_id` | Optional delegation relationship |
| `kind` | Approved credential product |
| `environment` | `production` or `sandbox` |
| `public_prefix` | Non-secret display/revocation prefix |
| `secret_verifier` | Slow hash/verifier only |
| `scopes` | Exact named grants |
| `constraints_version` | Operator caps/approvals snapshot reference |
| `generation` | Rotation/revocation fence |
| `created_at` / `expires_at` / `revoked_at` | Lifecycle |
| `last_used_at` / `last_action_id` | Coarse safe evidence |

Transitions: `issued -> active -> rotating -> retired`; any non-terminal state may become `revoked` or `compromised`. Secret plaintext exists only in the issuance response boundary.

`kind` is only `api_key` or `oauth_access`. Feature 007's opaque HttpOnly session is an imported request authority context, not this entity; it has no developer prefix, Feature 020 verifier or Feature 020 lifecycle row.

## OAuthClient / OAuthGrant

OAuth clients store exact redirect URIs, client type, approved scopes and owner. Grants bind authorization code/refresh-family to client, account, environment, issuer, audience, PKCE challenge, expiry and reuse state. Reuse of a rotated refresh token compromises/revokes its family.

## Feature011ActionRunProjection

| Field | Meaning |
|---|---|
| `action_run_id` | Feature 011 authoritative run identity |
| `action_id` / `contract_version` / `manifest_digest` | Exact immutable action generation |
| `status` / `outcome` | Feature 011 run truth |
| `provider_outcome` / `application_state` | Feature 010 dimensions, null only for non-payment actions |
| `correlation_id` | Safe cross-adapter correlation |
| `safe_result` / `problem` / `continuation` | Feature 011 stored projection |
| `as_of_sequence` / `as_of_time` | Projection freshness |

Feature 020 stores no ActionReceipt or action replay table. The legacy draft name `ActionReceipt`, if retained for compatibility during generation, is an alias of this authorized projection and cannot be a persistence or idempotency source.

## WebhookEndpoint

| Field | Meaning |
|---|---|
| `endpoint_id` | Stable ID |
| `account_id` / `environment` | Ownership boundary |
| `url_normalized` | Approved HTTPS destination |
| `event_allowlist` | Explicit subscriptions |
| `status` | `pending_verification`, `active`, `disabled`, `revoked` |
| `network_policy_version` | Validation policy evidence |
| `current_secret_verifier` / `previous_secret_verifier` | Unique endpoint signing keys, never plaintext after issue |
| `rotation_deadline` | Overlap end |
| `verified_at` / `disabled_at` | Lifecycle evidence |

## WebhookEvent / WebhookAttempt

`WebhookEvent` references one domain outbox event, stable event type/schema/digest, account/environment, resource partition and one strict discriminated least-data payload branch. Unknown/open payloads are ineligible. `WebhookAttempt` appends attempt ID, event/endpoint, lease generation, signed timestamp/key generation, destination resolution evidence, start/end, outcome class, safe response metadata and retry/DLQ decision.

Endpoint event states: `pending -> leased -> delivered`; failures return to `pending` until policy terminates into `dead_letter`. Replay creates a new delivery generation for the same event identity, never a new domain event.

## ConfirmationGrant

| Field | Meaning |
|---|---|
| `confirmation_id` | Internal identity |
| `token_verifier` | Hash only |
| `account_id` / `seller_destination_id` / `environment` | Exchange boundary |
| `purchase_ref` / `ever_now_id` | One authoritative purchased-Ever-Now resource |
| `feature010_operation_id` / `provider_capture_id` | Unique operation/capture binding |
| `provider_outcome` / `application_state` / `ledger_entry_ids` | Historic F010 result-application truth |
| `feature011_action_run_id` / `manifest_digest` | Completed action truth |
| `feature012_receipt_id` / `package_id` / `manifest_sha256` | Committed legal applicability/consent truth |
| `success_url_id` | Pre-approved account-owned destination |
| `issued_at` / `expires_at` | Fixed 15-minute window |
| `consumed_at` | Atomic one-use marker |

Grant creation is permitted only when the exact provider capture succeeded, the payment application is `applied`, the Feature 011 action run is complete and the Feature 012 receipt is committed. Setup, authorization, pending/unknown, inadmissible, break or compensation states have no grant transition. Exchange reauthorizes the current caller and rereads these historic references; it never trusts browser return state.

## SandboxAccountGeneration

Tracks sandbox account, monotonically increasing generation, deterministic scenario/seed, logical clock, reset actor/time and resource fences. Every sandbox job/event/action-run projection includes environment plus generation; stale-generation work terminates after crash/restart.

## AuditFact

Append-only facts cover credential lifecycle, scope changes, endpoint lifecycle, replay/reset, registry publication and policy/config changes. Facts contain safe actor/target/reason/digests; they never contain secrets, raw tokens or sensitive payloads.

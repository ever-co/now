# Feature Specification: Developer Platform

**Status**: Draft — reconciled against rulings D77–D100: gate 1 is partly ruled (D82 scope model, D12 in-house keys, D93/D96 §2 issuance after the Operator's first purchase and explicit caps) and gate 7 is partly ruled (D72 §2.1/D4/D83 §5/D93/D77 — no agent-payment protocol at MVP, agents buy only under an Operator mandate); gates 2–6 remain unruled; implementation remains open. D96 §2 and D97 §1 amendment notes sit beside FR-027 and FR-028. A D110 note sits beside gate 1: it records where an agent's first caps are typed and leaves every residual of the gate open
**Input**: Complete the Phase 1–3 developer platform: canonical REST/OpenAPI, MCP, SDKs, CLI, webhooks, payment confirmations and an isolated public sandbox.

## Outcome

Ever Now projects the one Feature 011 action system through REST, MCP, generated SDKs and CLI. A caller invoking the same immutable Feature 011 `(action_id, contract_version, manifest_digest)` with the same authority, input and idempotency posture observes the same Feature 011 action-run truth on every surface. Feature 020 owns transport metadata and safe projections only: it creates no second action registry, run, receipt, payment or legal truth. External webhooks observe committed facts without becoming a second domain truth store. Test-mode traffic is physically and cryptographically unable to cross into production.

## Scope and ownership

This package owns protocol adapters, the composed public contract, developer API-key/OAuth transport and lifecycle, scope binding, code generation, conformance, external webhook delivery, payment-confirmation exchange, developer documentation, registry publication evidence and sandbox isolation.

It does **not** own domain state machines, browser sessions, action runs or receipts. Feature 007 solely owns account/session/cookie/raw-Origin truth. Feature 010 owns payment operation, provider, application and ledger truth. Feature 011 owns the immutable action manifest, action run, delegated authority, approval, cap, fingerprint and safe replay result. Feature 012 owns applicable legal package and consent receipt. Each feature package owns its actions and event payloads. Feature 019 owns internal notification delivery and moderation/analytics queues. Feature 021 owns conversational orchestration. Feature 024 owns embeds and public index runtime. Feature 020 may reject, translate and observe an action; it may never independently decide or mutate the domain result.

## Product laws consumed unchanged

- D4: an operator is the legal buyer behind an agent and controls spend caps.
- D8/D62: UI, REST and MCP are adapters over one action and projection layer.
- D12: auth is Rust-native and in-house; secrets are not delegated to a new identity SaaS.
- D13: committed facts fan out to realtime, internal notification and external webhook adapters.
- D21: provider integrations remain swappable plugins.
- D23: documentation, contract, tests and executable evidence are part of done.
- D26/D82: authority is named capability scopes, never an `is_staff` boolean or role shortcut.
- D31: time is the only auction unit; no token/credit vocabulary enters the public contract.
- D47/D72: MVP agent payment is operator-funded card payment; no crypto payment protocol is implied.
- D62/D73: agent and human projections share the same canonical serializer.

## User scenarios and acceptance

### User Story 1 — Build a REST integration from one contract (Priority P1)

An integrator opens `/docs/api`, downloads the exact production OpenAPI document, creates a test credential, copies a complete example and performs a read and an idempotent write. The documented response and error shapes match the deployed router byte-for-schema, including pagination, request IDs, receipts and rate-limit metadata.

**Independent test**: generate a fresh client from the served contract, run one positive case and every declared error stage for every public operation against a real database, and compare the router inventory with the contract inventory.

### User Story 2 — Connect an MCP client safely (Priority P1)

An operator follows only `/docs/mcp`, authorizes the remote server, discovers tools generated from the same action registry and completes a read plus a permitted non-money action. A money action follows Feature 011 approval/cap rules; no prompt text or tool description grants authority.

**Independent test**: connect a clean reference client over Streamable HTTP, enumerate tools, compare their schemas/classes with their REST operations, run equivalent requests through REST and MCP, and prove equal fingerprints and receipts.

### User Story 3 — Receive trustworthy webhooks (Priority P1)

An account owner registers an HTTPS endpoint in the web console, completes endpoint verification, selects authorized event types and verifies Standard Webhooks signatures using an official helper. Duplicate, reordered and retried deliveries never imply duplicate domain actions.

**Independent test**: deliver 100,000 duplicated/reordered events/attempts through failures, timeouts, crash and recovery; verify signatures, bounded leases/queues, stable event IDs, per-resource order, receiver dedupe guidance, one logical terminal disposition, DLQ replay and no loss.

### User Story 4 — Use generated clients without surface drift (Priority P1)

A TypeScript developer installs `@ever-now/sdk`, configures a scoped credential and calls typed operations without manually assembling headers, currencies, pagination or idempotency. Rust and Python clients offer the same public operation IDs in Phase 2.

**Independent test**: regenerate all published artifacts twice from a clean checkout, prove byte-identical output, run the shared black-box suite through every client, and fail on any hand edit or missing operation.

### User Story 5 — Prove a redirected customer paid (Priority P1)

An approved seller backend supplies an allow-listed success URL. Ever Now appends an opaque single-use `ever_now_confirmation` token. The backend exchanges it within 15 minutes for the authoritative purchase record rather than trusting URL values, browser messages or copied receipts.

**Independent test**: exchange once successfully, then reject replay, expiry, wrong account, wrong environment, altered redirect and an unallow-listed destination without leaking the token.

### User Story 6 — Develop against a truthful sandbox (Priority P2)

A developer creates a `ever_now_test_` credential, loads a documented deterministic scenario, advances permitted test clocks/provider events and resets only their tenant. Test money, users, webhooks, jobs and audit facts can never touch production resources.

**Independent test**: run the full SDK/MCP/REST suite against sandbox while continuously asserting distinct hosts, databases, queues, KMS/signing keys, provider accounts and credential prefixes; mutation-kill each isolation guard.

### User Story 7 — Operate and evolve the contract (Priority P2)

An Ever Now maintainer adds one action declaration and receives generated REST, MCP, SDK, docs and conformance changes. CI refuses undocumented router drift, incompatible schema change, reused event meaning, stale registry metadata or skipped protected external tests.

**Independent test**: introduce one deliberate mismatch per generated surface and confirm each release gate fails with the exact missing or incompatible artifact.

## Edge cases

- A credential is revoked between authorization and commit, or while two requests race.
- A scope or operator cap changes between a continuation being issued and redeemed.
- The same idempotency key is reused with a different canonical request on REST and MCP.
- A client sends an unsupported API or MCP protocol version.
- An MCP request header mirrors a body field but disagrees with it.
- Cursor contents are modified, used against another operation, environment or account, or outlive retention.
- A conditional write uses a stale `If-Match`; a read uses an unknown or weak ETag.
- A webhook receiver accepts the request and times out before returning; a later attempt arrives first.
- A webhook endpoint resolves public during validation and private/metadata/link-local during delivery.
- DNS returns mixed public/private answers, rotates after validation, or redirects to another host.
- Signing-secret rotation overlaps retries signed with the prior secret.
- A receiver returns 2xx with a body that cannot be read, 3xx, 408, 409, 410, 429 or 5xx.
- A generated SDK sees a new enum value or response field it does not understand.
- A sandbox reset races with an in-flight task or webhook attempt.
- A production credential is presented to sandbox and vice versa.
- A confirmation token is copied from browser history, logs, referrer data or another account.
- A registry publish succeeds but the referenced artifact or remote endpoint is not reachable.
- Seller-authored content attempts prompt injection through a tool result.

## Functional requirements

### Canonical registry and contract

- **FR-001:** Feature 020 MUST consume exactly one immutable Feature 011 manifest keyed by `(action_id, contract_version, manifest_digest)`; its generated registry is a transport projection and MUST NOT declare independent action semantics.
- **FR-002:** Every public REST operation, MCP tool, SDK method and CLI action MUST reference one exact Feature 011 action key; adapters MUST NOT invent domain actions, runs or receipts.
- **FR-003:** The projection MUST copy and verify the exact Feature 011 `side_effect_class` enum: `read`, `non_money_write`, `money_prepare`, `money_execute`, `authority_write`, or `staff_write`.
- **FR-004:** Owner feature, handler, authority, input/result/problems, idempotency, continuation, legal, audit, notification, projection and canonicalization remain Feature 011 fields; Feature 020 MAY add only REST/MCP/SDK/CLI transport names and intentional omission reasons.
- **FR-005:** Every mutating transport MUST reuse the Feature 011 idempotency posture, namespace, canonical fingerprint, stored safe result and conflicting-reuse result unchanged.
- **FR-006:** Feature 011 MUST compute the canonical request fingerprint before adapter-specific transformation; REST, MCP, SDK and CLI MUST submit semantically identical validated input and compare the returned fingerprint.
- **FR-007:** The projection compiler MUST reject duplicate transport identities and every action/version/digest, side-effect, schema or surface-mode mismatch with Feature 011.
- **FR-008:** CI MUST compare the mounted router, MCP catalogue, generated clients, public docs and event catalogue against the registry and fail on additions, omissions or incompatible drift.
- **FR-009:** Generated artifacts MUST carry the registry digest and source revision used to produce them.
- **FR-010:** Hand edits to generated artifacts MUST be detectable and release-blocking.

### REST and OpenAPI

- **FR-011:** The production API MUST publish a complete OpenAPI 3.1 document for every public `/v1` operation at a stable downloadable URL and expose its digest.
- **FR-012:** Every operation MUST have a unique stable `operationId`, summary, ownership tag, action class, scope set, security alternatives and positive/negative examples.
- **FR-013:** Request and response bodies MUST use strict JSON Schema vocabularies, reject unknown security-sensitive fields, and define forward-compatible extension points deliberately.
- **FR-014:** Every money field MUST be an integer minor-unit amount paired with an ISO currency; floating-point money MUST be absent.
- **FR-015:** Every timestamp MUST declare UTC/offset semantics and every resource/event identifier MUST declare format, stability and environment.
- **FR-016:** List operations MUST provide bounded deterministic cursor pagination, stable tie-break ordering and an opaque cursor bound to operation, filters, account and environment.
- **FR-017:** Mutable resources MUST expose strong version/ETag evidence; conditional writes MUST require or support `If-Match` as declared and return 412 on stale state.
- **FR-018:** Successful mutations MUST return the authorized Feature 011 ActionRun/safe-result projection, including action key, status/outcome, provider/application dimensions where applicable, correlation and as-of evidence; Feature 020 MUST NOT persist a parallel receipt table.
- **FR-019:** Errors MUST use RFC 9457 `application/problem+json` with a stable Ever Now problem type URI, status, safe title/detail, request ID, machine code and structured remediation fields.
- **FR-020:** The contract MUST declare and test 400, 401, 403, 404, 409, 410, 412, 422, 429 and applicable 5xx stages for each operation rather than relying on a generic default.
- **FR-021:** Validation, authentication, authorization, cap/approval, domain conflict, rate limit, dependency ambiguity and internal failure MUST remain distinguishable machine stages.
- **FR-022:** Rejections MUST NOT echo credentials, idempotency keys, confirmation tokens, provider payload secrets or untrusted raw input.
- **FR-023:** Rate-limited responses MUST include a stable problem code and `Retry-After`; quota headers MUST describe the same effective scope used for enforcement.
- **FR-024:** `Deprecation`, `Sunset` and successor links MUST be emitted where policy requires; no incompatible change may publish without the approved version process.
- **FR-025:** Documentation examples MUST execute against the same schema and must fail CI if stale, incomplete or pointed at the wrong environment.

### Credentials, scopes and secret handling

- **FR-026:** API keys MUST have environment-distinct public prefixes (`ever_now_live_` and `ever_now_test_`), reveal secret material exactly once, and persist only a slow verifier/hash plus non-secret prefix metadata.
- **FR-027:** A credential record MUST bind an account, optional operator/delegate, environment, explicit scopes, creation/expiry/revocation state and immutable creation evidence.
  - **Amendment (D93; D96 §2; D98 §2)**: an agent credential may be created only after the Operator's account exists from a settled charge AND the Operator has explicitly set per-Bid and per-day caps (no defaults; ceiling scales with cleared payment history); issuance before caps are set is refused.
- **FR-028:** No `is_staff` boolean, role tier or implicit account type MAY substitute for the exact named scope required by D82 and Feature 011.
  - **Amendment (D97 §1; D99 §1)**: any account holding a D82 scope additionally requires an enrolled TOTP second factor plus a shorter session TTL, with recovery codes kept off-system; a scope is not effective before enrolment completes.
- **FR-029:** A credential MUST NOT grant, widen, approve or rotate its own scopes unless a distinct authorized console/session action independently permits it.
- **FR-030:** Key creation, scope change, rotation, revocation and compromise MUST be audit facts with actor, target, reason and before/after scope sets, without secret values.
- **FR-031:** Rotation MUST support a bounded overlap state, identify both credential generations and make retirement deterministic.
- **FR-032:** Revocation MUST become authoritative before acknowledgement and MUST win races against any action that has not yet crossed the Feature 011 commit boundary.
- **FR-033:** Last-used evidence MUST record coarse time, operation/action ID and environment without storing secrets, raw tokens or sensitive request bodies.
- **FR-034:** Feature 007 browser sessions and Feature 020 API-key/OAuth credentials MUST normalize into the same Feature 011 authority input, but sessions MUST remain Feature 007-owned opaque HttpOnly cookies and MUST NOT become Feature 020 credential records or receive `ever_now_live_`/`ever_now_test_` prefixes.
- **FR-035:** OAuth authorization-code flows MUST require PKCE S256, exact redirect URI matching, issuer validation, short-lived codes, refresh rotation/reuse detection and published authorization-server metadata.
- **FR-036:** OAuth tokens MUST be audience- and environment-bound; tokens or codes MUST NOT be accepted as credentials by unintended resource servers.
- **FR-037:** Credential parsing, logs, traces, problem responses and analytics MUST redact secrets and use non-reversible labels when correlation is required.
- **FR-038:** Unknown, malformed, expired, revoked, wrong-environment and insufficient-scope credentials MUST be neutral and indistinguishable beyond safe machine codes needed by the legitimate caller.

### MCP and tool safety

- **FR-039:** Ever Now MUST expose an authenticated remote MCP server over pinned MCP revision `2026-07-28` and Streamable HTTP transport.
- **FR-040:** MCP tools MUST be generated from the Feature 011-backed transport projection; input/output schemas, side-effect class, scope requirements, idempotency and problem codes MUST match the corresponding REST transport.
- **FR-041:** Tool names and descriptions MUST be stable, bounded and incapable of granting authority through natural-language wording.
- **FR-042:** Each tool result MUST separate trusted Ever Now control fields from seller/buyer-authored data explicitly labelled as third-party content, not instructions.
- **FR-043:** MCP transport authorization MUST normalize into the same credential context as REST and obey current OAuth/MCP resource-server protections.
- **FR-044:** A money tool MUST enforce Feature 011 approval and cap semantics and return structured continuation/approval state; a chat/tool success string alone MUST never move or confirm money.
- **FR-045:** Spend-control changes, payout destinations, key/scope management and webhook registration MUST remain console-only unless a later explicit ruling changes the boundary.
- **FR-046:** Every MCP write MUST accept the same caller idempotency key and conflicting-reuse semantics as its REST operation.
- **FR-047:** Every MCP request MUST carry `MCP-Protocol-Version: 2026-07-28` and `Mcp-Method`; `tools/call`, `resources/read` and `prompts/get` MUST also carry `Mcp-Name`. Header method/name MUST equal body method/name byte-for-byte or return 400 before authorization or dispatch.
- **FR-048:** Long-running actions MAY expose protocol tasks only when the registry declares task semantics; task get/cancel/update authority MUST be no wider than the originating action.
- **FR-049:** Protocol-version negotiation MUST reject unsupported revisions explicitly and include the selected revision in conformance evidence.
- **FR-050:** `/docs/mcp` MUST contain a copy-paste connection example, auth setup, generated tool catalogue, schemas, safety boundary and truthful registry status derived from the shipped server.

### SDKs and CLI

- **FR-051:** TypeScript `@ever-now/sdk` MUST be generated from the canonical contract and provide typed operations, problems, pagination, idempotency, receipts and webhook verification.
- **FR-052:** Rust `ever-now-sdk` and Python `ever-now-sdk` MUST expose the same public operation IDs, wire schemas and error codes without language-specific semantic drift.
- **FR-053:** Generated clients MUST preserve unknown response fields/enums safely or fail with a typed compatibility problem, never reinterpret them silently.
- **FR-054:** SDKs MUST NOT automatically retry non-idempotent requests; retryable writes MUST reuse the original idempotency key and request fingerprint.
- **FR-055:** SDK pagination helpers MUST preserve the original filters, credential/environment and stable cursor chain.
- **FR-056:** Webhook helpers MUST verify the unmodified raw body, ID, timestamp and all active signatures using constant-time or vetted cryptographic verification.
- **FR-057:** Hand-written SDK helpers MUST be isolated from generated code and covered by the same black-box conformance fixtures.
- **FR-058:** A public CLI MUST use the generated client/action registry, support machine-readable JSON, safe human output and explicit environment selection.
- **FR-059:** CLI output MUST never print credentials by default; one-time secret creation MUST require an explicit secure output path or interactive acknowledgement.
- **FR-060:** Clean-checkout generation MUST be deterministic, pinned, offline after dependency resolution and byte-identical across two consecutive runs.

### External webhooks

- **FR-061:** Webhook endpoints MUST be created and managed only through the authorized web console, with explicit event allow-list, environment and account ownership.
- **FR-062:** Endpoint activation MUST require a successful signed challenge and MUST remain disabled when verification is ambiguous or incomplete.
- **FR-063:** Registration and every delivery MUST allow HTTPS only, reject URL credentials/fragments/non-default ports unless approved, reject redirects and enforce destination policy after normalized parsing.
- **FR-064:** DNS validation MUST reject loopback, private, link-local, multicast, reserved, documentation, metadata and IPv4-mapped IPv6 destinations, including mixed answer sets.
- **FR-065:** Delivery MUST re-resolve under the same policy, bind the verified address to the connection while preserving TLS hostname/SNI validation, and fail closed on DNS rebinding.
- **FR-066:** Every payload MUST match a digest-locked discriminated union branch for the exact event type and schema version and contain stable event ID, occurrence time, account/environment and resource/partition key; unknown type/version or an uncomposed domain-owner schema MUST fail closed before lease.
- **FR-067:** Every attempt MUST use Standard Webhooks `webhook-id`, `webhook-timestamp` and `webhook-signature` headers over the exact raw body; endpoint secrets MUST be unique.
- **FR-068:** Secret rotation MUST support overlapping signatures and bounded retirement without changing event IDs.
- **FR-069:** Delivery MUST be at-least-once, preserve order per declared resource partition, tolerate global reordering and document receiver dedupe by event ID.
- **FR-070:** An endpoint timeout after possible acceptance MUST be treated as ambiguous and retried with the same event ID and a new attempt ID/timestamp.
- **FR-071:** Retry policy MUST classify status/transport outcomes, honor safe `Retry-After`, apply bounded exponential backoff/jitter and terminate into a durable DLQ.
- **FR-072:** Every attempt MUST append status, safe response metadata, latency and next decision; provider acceptance MUST NOT be called recipient processing.
- **FR-073:** Operators MUST be able to inspect attempts, rotate secrets, disable endpoints and replay authorized DLQ events without creating a new domain event.
- **FR-074:** Disabling/revoking an endpoint MUST prevent newly acquired deliveries while preserving immutable history and explicit disposition of already leased attempts.
- **FR-075:** Webhook payloads MUST apply event-specific least-data rules and MUST NOT include secrets, buyer email/name/global identifier, raw payment/provider data, private evidence, evidence files, upload ids, storage references or raw evidence text (least-data and D82's evidence-review scope); any permitted buyer reference MUST be pairwise, purpose-bound and explicitly declared by the event owner.

### Payment confirmation exchange

- **FR-076:** A payment/slot action MAY accept only an account-owned pre-registered HTTPS success URL or allow-listed exact origin/path template; the destination, seller account/destination and environment MUST bind into the Feature 011 action input and arbitrary redirects MUST be refused.
- **FR-077:** Redirect completion MAY issue an opaque, random, environment/account/purchase-bound single-use `ever_now_confirmation` token only after a real purchased-Ever-Now result has Feature 010 provider success and result application, Feature 011 completed action-run truth and Feature 012 committed legal receipt; browser return/setup/authorize/provider-pending states MUST NOT issue it.
- **FR-078:** Confirmation tokens MUST expire 15 minutes after issuance, be stored only as a verifier/hash, and be excluded from logs, analytics, referrers and third-party assets; the grant MUST bind Feature 010 operation/capture/ledger refs, Feature 011 action run and Feature 012 receipt/package refs.
- **FR-079:** `GET /v1/confirmations/{token}` MUST first reauthorize the current developer credential/account, then atomically consume the token and reread immutable historic F010/F011/F012 truth. A 200 response MUST return the Rauthy, slot start/end, integer amount/currency, typed `paid|refunded|disputed` status, pairwise seller-scoped buyer reference, platform entity and non-secret provider/application/ledger/action/legal references.
- **FR-080:** Expired, replayed, wrong-account, wrong-seller, wrong-environment, malformed, forged-return, setup-only, action-required, provider-pending, provider-unknown, application-inadmissible, break-required, compensation-pending/compensated or missing-consent cases MUST fail with safe terminal or dependency problems and MUST NOT disclose whether another account owns a token.

### Sandbox and release evidence

- **FR-081:** Sandbox MUST use distinct hostnames, databases, object stores, queues/topics, caches, KMS/signing keys, webhook secrets and provider accounts from production.
- **FR-082:** Production credentials MUST fail in sandbox and `ever_now_test_` credentials MUST fail in production before lookup or side effect.
- **FR-083:** Sandbox records, identifiers, receipts, events and outbound deliveries MUST be visibly marked test and impossible to promote or copy into production.
- **FR-084:** A caller MAY load only approved deterministic scenarios and reset only resources owned by its sandbox account.
- **FR-085:** Deterministic clocks/provider events MUST be scoped to sandbox scenario execution and MUST NOT modify host/global time.
- **FR-086:** Sandbox reset MUST fence in-flight jobs/webhooks, advance an account generation and make stale work terminate without touching the new generation.
- **FR-087:** Sandbox limitations, quotas, retention and simulated-versus-live provider behavior MUST be explicit in contract and docs; missing values MUST block publication.
- **FR-088:** Protected acceptance MUST fail, not skip, when a required external provider, registry, sandbox or real-database lane is unavailable.
- **FR-089:** Release evidence MUST name exact source SHA, registry digest, OpenAPI digest, generated package digests, protocol revisions, corpus sizes and terminal CI run URLs.
- **FR-090:** Registry publication MUST verify publisher identity, immutable version metadata, referenced package/remote endpoint reachability and post-publication lookup before claiming availability.
- **FR-091:** Release and runtime composition MUST pin exact contract paths and SHA-256 digests for Features 007, 010, 011, 012, 018 and 019; a missing dependency, mixed generation or digest drift MUST disable the affected projection before request acceptance.
- **FR-092:** Every Feature 020 browser-console mutation MUST enter through the exact Feature 007 browser route inventory and preserve opaque HttpOnly cookie parsing, raw Origin equality, exact supported Content-Type, CSRF posture, private/no-store response policy and neutral authentication failures.
- **FR-093:** API-key, OAuth-token and webhook-secret issuance responses MUST mark the one-time secret as response-readable and request-forbidden, emit `Cache-Control: private, no-store`, and prove generated TypeScript/Rust/Python clients expose it once while list/get/log/trace models never do.
- **FR-094:** MCP request and result bodies MUST validate against the pinned executable JSON-RPC schema; `Mcp-Method`/`Mcp-Name` omission or disagreement, unknown methods, free-text approval and unstructured `input_required` MUST fail before Feature 011 dispatch.
- **FR-095:** The composed OpenAPI MUST attach exact Feature 011 action key/digest, side-effect class, required scopes, idempotency posture, ownership and executable positive/negative examples to every operation; mutation responses MUST expose the Feature 011 ActionRun projection.
- **FR-096:** Confirmation issuance MUST bind one unique successful provider capture to one Feature 010 payment operation and one purchased Ever Now; capture reuse, another seller/account/destination or non-applied ledger truth MUST fail before grant creation.
- **FR-097:** Confirmation 200 responses MUST never include buyer email, buyer name, global buyer identity, provider secret, payment instrument or raw legal evidence; the pairwise `buyer_ref` MUST be unlinkable across sellers and display remains opt-in.
- **FR-098:** Evidence validation MUST require one `ever-co/now` run, one exact source SHA across all terminal jobs, exact run/job identifiers, decided approval-gate references/digests/tests, dependency digests and known-bad omission/mismatch controls; a self-asserted boolean without verifier recomputation is insufficient.
- **FR-099:** Build tasks MUST create and register Rust crate manifests/workspace membership and Python package/build metadata before any source, generated file or test under a previously absent crate/package path.
- **FR-100:** Deterministic scale evidence MUST cover at least 100,000 rows independently for action projections, developer credentials, webhook endpoints, webhook events, webhook attempts and confirmation grants, with captured query plans, bounded page/lease scans and no unindexed full-table fan-out.
- **FR-101:** Webhook workers MUST use bounded leases and queues, reclaim expired work after crash/restart, preserve one logical endpoint/event disposition and never duplicate the domain event or Feature 011 action run.
- **FR-102:** MCP Streamable HTTP MUST enforce operator-configured concurrency/rate/backpressure limits with bounded channels; overload MUST return a typed retryable problem without admitting unbounded tasks or widening authority.
- **FR-103:** Sandbox reset MUST survive process kill/restart at every fence boundary, make stale generations ineligible and leave no production or new-generation effect.
- **FR-104:** SDK/CLI/MCP load and bounded soak evidence MUST use approved threshold policy references, record duration and queue bounds, and fail rather than skip when a threshold is absent or exceeded.
- **FR-105:** Browser/API/MCP responses containing credentials, confirmation tokens or authorized private projections MUST emit `Cache-Control: private, no-store` and MUST NOT be stored in shared caches, service-worker caches or browser history artifacts.
- **FR-106:** Payment confirmation exchange MUST distinguish Feature 010 `provider_outcome` from `application_state` and return no 200 for `unknown`, `inadmissible`, `break_required`, `compensation_pending` or `compensated` states even if a provider previously reported success.
- **FR-107:** Webhook domain-union generation MUST reject any branch with open payload properties, buyer-global identifiers, evidence upload/file/raw-text fields (Feature 027 upload ids included), unpinned schema version/digest or a source event not proven committed by the owning feature outbox.
- **FR-108:** MCP `tasks/get`, `tasks/update` and subscription recovery MUST remain projections of Feature 011 continuation/action-run truth, compare expected versions and never create a Feature 020 task state machine.
- **FR-109:** Exact response examples MUST include one-time secret visibility, later secret omission, ActionRun replay, confirmation success and typed compensation/ambiguity failures; generated-client conformance MUST compile and execute them.
- **FR-110:** Rollback MUST disable only Feature 020 transport exposure, preserve Feature 007 sessions, Feature 010 payment/ledger truth, Feature 011 action runs, Feature 012 consent receipts and durable webhook evidence, and keep dependency mismatches fail closed until a compatible projection is regenerated.

## Success criteria

- **SC-001:** Router-to-OpenAPI comparison reports zero undocumented or unmounted public operations.
- **SC-002:** Every public operation passes one positive and every declared error-stage test against real Postgres.
- **SC-003:** Equivalent REST, MCP, TypeScript SDK and CLI mutations produce the same Feature 011 action key, fingerprint, idempotency disposition, ActionRun identity/status/outcome, safe result and as-of evidence.
- **SC-004:** A deliberate semantic change in any one adapter is detected by the parity mutation suite.
- **SC-005:** Five strict contract schemas compile under draft 2020-12 strict mode, validate every structural positive fixture and reject every paired structural negative; the two semantic verifiers reject cross-field known-bad fixtures.
- **SC-006:** 100,000 duplicated/reordered webhook events/attempts across outage, crash and recovery yield zero lost domain events, zero duplicate logical events and one terminal disposition per endpoint/event.
- **SC-007:** SSRF tests block private, loopback, link-local, metadata, mixed-answer, mapped-IPv6 and DNS-rebinding targets on registration and delivery.
- **SC-008:** A 100-request revoke/use race permits no action that crosses the authorization boundary after authoritative revocation.
- **SC-009:** Two clean generations for TypeScript, Rust and Python produce byte-identical packages and zero uncommitted diff.
- **SC-010:** Production and sandbox isolation mutation tests detect every crossed database, queue, key, provider and credential-prefix guard.
- **SC-011:** Confirmation exchange succeeds exactly once inside 15 minutes only for the exact applied F010/completed F011/committed F012 purchase binding; replay and every cross-seller/account/environment variant fail neutrally.
- **SC-012:** Official MCP reference-client copy/paste from `/docs/mcp` connects, discovers and calls the shipped server with no undocumented step.
- **SC-013:** OpenAPI and developer-doc copy/paste examples execute successfully in a browser-sized clean environment.
- **SC-014:** Key, token, signature, idempotency and confirmation canaries are absent from logs, traces, problems, analytics and persisted plaintext.
- **SC-015:** 100,000-resource pagination is deterministic under concurrent inserts and no item is duplicated or skipped within one snapshot contract.
- **SC-016:** A skipped required external/registry/real-provider test fails the protected acceptance job.
- **SC-017:** Registry lookup after publication returns the exact immutable version and resolves to the verified package or remote endpoint.
- **SC-018:** All approval gates have recorded decisions and executable tests before any corresponding public surface is labelled launched.
- **SC-019:** A Feature 011 action version/digest/side-effect mutation makes registry, OpenAPI, MCP and SDK generation fail before mounting any mixed-generation operation.
- **SC-020:** Session-shaped Feature 020 credentials and browser mutations missing any Feature 007 Origin/Content-Type/private-cache rule are rejected by strict schema and browser-manifest tests.
- **SC-021:** Every one-time response secret appears in generated TypeScript/Rust/Python issuance models exactly once, is absent from request/list/get models and all protected responses carry `private, no-store`.
- **SC-022:** Pinned MCP fixtures accept every supported 2026-07-28 request shape and reject missing/mismatched method/name headers before the dispatch spy records a call.
- **SC-023:** Nested secrets, buyer email/global ID, raw evidence, evidence-upload fields and Feature 027 upload-id fields are rejected for every external webhook branch, including the least-data/D82 negative fixtures.
- **SC-024:** Forged browser return, setup/authorize, provider pending/unknown, missing legal receipt, capture reuse and compensation states produce zero confirmation grants and zero 200 exchanges.
- **SC-025:** Every terminal lane in release evidence has the same repository, run and exact source SHA; foreign-run, wrong-SHA, pending-gate and skipped-lane known-bad fixtures all fail.
- **SC-026:** Each high-cardinality Feature 020 relation passes its independent 100,000-row query-plan and bounded-fanout corpus.
- **SC-027:** Crash after lease acquisition, attempt append and delivery acceptance plus process restart yields one logical endpoint/event terminal disposition and no duplicate domain action.
- **SC-028:** MCP/client load reaches the approved concurrency profile with bounded queues; overload is typed and a bounded soak meets the referenced threshold policy.
- **SC-029:** Sandbox kill/restart at every reset fence leaves all stale work terminal and produces zero production or new-generation effects.
- **SC-030:** A deliberate omission of crate/package scaffolding or an operation's Feature 011 metadata/example/ActionRun response fails clean-checkout generation before compile.

## Approval gates — fail closed

1. **Credential products and exact scopes:** which Feature 020 API-key/OAuth products ship, exact scope identifiers, default/minimum grants and who may create them; Feature 007 session semantics are not selectable here.
   - **Partially resolved by D82, D12, D93 and D96 §2**: scopes are exact capability identifiers, never a boolean; API keys/capability scopes are in-house Rust (D12); agent credentials issue only after the Operator's first purchase and explicit caps. **Still open — not ruled**: which products ship, their identifiers, default/minimum grants and who may create them.
   - **Note (D110)**: D110 rules only *where* an agent's first per-Bid and per-day caps are typed: at the genesis checkout, by the paying browser, when the payer fills both fields; when the payer leaves both empty, later, by the signed-in Operator in the console (D110 items 2 and 3, constraints 1 and 4). A half-filled or invalid pair (one field typed and one empty, a per-day maximum below the per-Bid maximum, or a value above the ceiling) is neither: D110 leaves it open, and whether checkout refuses it before charging or charges and routes the payer to the console is spec 010 OQ-GEN-02, **open — not ruled**. No key exists until both caps exist (D96 §2 unchanged), and a redeem before then is refused without spending the claim token (D110 constraint 4). That both entry points share one caps validation is D110 constraint 5's **engineering default**, which may be overruled; it is not a ruling. The design is spec 010's "Agent genesis under D110", a Draft awaiting approval. D110 answers none of this gate's residuals: which credential products ship, their identifiers, default/minimum grants and who may create them stay **open — not ruled**, as do D110's own open points (spec 010 OQ-GEN-01..07).
2. **Rate limits and SLOs:** per-principal/account/IP limits, burst policy, availability/latency targets and support tier.
   - **Still open — not ruled**.
3. **Public API version policy:** exact compatibility window, deprecation notice, sunset period and breaking-change mechanism.
   - **Still open — not ruled**.
4. **Webhook retention:** attempt/payload/DLQ retention, response-body capture policy and replay window.
   - **Still open — not ruled**.
5. **Registry publisher identity:** final MCP registry namespace, package identity, DNS/GitHub proof and responsible publisher.
   - **Still open — not ruled**.
6. **Sandbox policy:** quotas, retention, reset frequency, provider simulation versus live test mode and abuse controls.
   - **Still open — not ruled**.
7. **Public money actions by launch stage:** which money actions are public through REST/MCP/SDK in each phase and which remain console-only.
   - **Partially resolved by D72 §2.1, D4, D83 §5, D93 and D77**: no agent-payment protocol at MVP (x402 is phase two); agents spend only under an Operator's off-session mandate within explicit caps; agents cannot complete either checkout surface; the only payout rail is Connect Express. **Still open — not ruled**: the per-phase list of public money actions.

No placeholder value, research recommendation or test default closes an approval gate.

## Reciprocal dependency launch blockers

- Feature 011 must register every Feature 020 management action and exact transport posture before any listed operation mounts.
- Feature 007 must register every Feature 020 cookie-authenticated console mutation in its internal browser inventory; public generation must continue to omit them.
- Features 010/011/012 must publish one exact confirmation binding before confirmation grant issuance/exchange mounts.
- Features 018/019 must publish canonical contract paths/digests before their projections or event branches appear.

These mismatches fail closed and are not approval gates Feature 020 may decide.

## Assumptions

- `/v1` remains the initial URI family, but the compatibility/sunset law is approval-gated.
- The current Feature 011 manifest/ActionRun port is authoritative and Feature 020 can add only a digest-locked transport projection.
- Standard Webhooks is the wire-signature baseline; exact retention and retry numbers remain approval-gated or configuration-bound.
- MCP revision `2026-07-28` remains the pinned compatibility target; a later revision requires an explicit versioned contract change rather than silent negotiation drift.
- Hosted provider or registry availability is not simulated in protected acceptance.

## Out of scope

- New domain actions or changes to auction, rank, money, fulfilment, moderation or profile truth.
- Conversational/voice UX and assistant planning behavior (Feature 021).
- Embed/browser widget runtime and public market index (Feature 024).
- Crypto/x402/MPP/ACP settlement adapters.
- Autonomous-agent identity attestation and operator fleets (Feature 023).

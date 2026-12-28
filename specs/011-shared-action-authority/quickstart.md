# Quickstart: Implementing and Verifying Feature 011

This is an implementation handoff, not evidence that Feature 011 exists today. Commands and target test names describe the planned interface and must be adjusted only through an approved spec amendment if implementation placement changes.

## 1. Read the gates before coding

Start with:

```powershell
Get-Content specs/011-shared-action-authority/spec.md
Get-Content specs/011-shared-action-authority/research.md
Get-Content specs/011-shared-action-authority/contracts/action-contract.schema.json
Get-Content specs/011-shared-action-authority/contracts/examples/canonical-vectors.json
```

Do not enable numeric cap/period/approval/rotation/retry/lease/backoff defaults, staff money powers, the D78 suspension threshold, legal wording, or an invented reauthentication carrier while its gate is open. D77 Connect-Express-only, D78 free-counted-evidence, and D79 2h-below-8h/24h-at-or-above are fixed. Feature 007 has no reauthentication contract (OWN-08), Feature 010 lacks the private mailbox-continuation port (DEP-010-01), Feature 007's candidate v2 still mismatches the Features 011/012 legacy tombstone operation ID while v1 remains wire-incompatible drift evidence (DEP-007-02), and current Feature 015 publishes the frozen input but not the named post-win callable/result interface (DEP-015-01); gated actions remain disabled.

## 2. Start Postgres and establish the baseline

Feature 011 persistence/concurrency tests require real Postgres.

```powershell
docker compose up -d postgres
$env:DATABASE_URL = 'postgres://ever_now:ever_now@localhost:5432/ever_now'
cargo test --workspace
pnpm test
```

If Postgres is unavailable, that is not a passing run. Do not substitute SQLite or an in-memory repository for migration, idempotency, cap, lease, refund/release, or concurrency tests.

## 3. Implement red controls first

Before adding the happy path, create tests/fixtures that must fail for:

- adapter calls a handler directly;
- adapter injects a principal, operator, scope, surface, legal snapshot, or staff capability;
- an `internal_only` worker action executes on web, REST, assistant, MCP, or admin;
- plugin applies effects or calls a provider;
- assistant executes money after chat/voice confirmation;
- revoked/superseded credential starts new work;
- a stale pre-transaction credential/policy check authorizes after revoke/swap or a lock group inverts;
- multiple credentials overspend one operator cap;
- approval is consumed twice or after a fingerprint change;
- an effect/legal manifest omits posture-specific idempotency/projection/handler/canonicalization, or account-created event/inbox evidence adoption is removed;
- legal package/receipt is omitted from the fingerprint or local legal challenge codes drift from Feature 012;
- Feature 010 provider outcome and application state are collapsed into one status;
- buyer refund and silence release both win;
- current Feature 010 T075 substitutes for the missing private port, current Feature 015 input schema is treated as a callable/result contract, Feature 011 writes post-win state, D77 facilitated succeeds, D78 omits fee/count, or D79 drifts at 8h;
- seller appeal pauses/reverses refund;
- staff boolean bypasses capability check;
- denial attempt/audit, notification/projection outbox, exact retry fence/exhaustion, private no-store, or staff polling parity is omitted;
- the realtime projection accepts a mutation command;
- OpenAPI/MCP/assistant/web/worker/admin metadata drifts from the registry;
- a hot query loses its index or becomes unbounded.

Run each control with the violation deliberately enabled once and record the red result in the implementation PR evidence.

## 4. Build in the planned order

1. Pure action IDs, versions, manifest, authority references, and stable problems.
2. Strict manifest validation, exact JCS bytes/shared vectors, registry digest/duplicate checks.
3. Credential families/versions, hashing, scope/target/policy/capability resolution.
4. Additive Postgres tables for action attempt/run, both namespaces, account-created inbox/evidence, approval/reservation, fenced retry continuations, audit/delivery/projection outbox.
5. Global locks, in-transaction current-authority revalidation, denial evidence, and dispatcher context.
6. Post-commit workers and callback-as-action continuation.
7. All six adapter bindings, authenticated D64 status projection, and generated conformance.
8. Imported Feature 007/009/010/012/015 flows; keep signed-out dispatch blocked until the new Feature 010 private port exists and post-win target blocked until Feature 007 v2 exists.
9. Scale, browser, mutation, migration, and rollback gates.

Keep adapters thin. A route or tool should select a fixed action/version, parse transport input, and call the dispatcher. It should not resolve an operator, evaluate scopes, calculate caps, check legal consent, or translate a problem into a different semantic result.

## 5. Contract validation

Install tooling through the repository's approved package workflow; do not globally pin an unreviewed version. The target checks are:

```powershell
Push-Location specs/011-shared-action-authority
npx --yes '@redocly/cli@2.12.2' lint contracts/openapi.yaml --format=stylish
Pop-Location
npx --yes --package ajv-cli@5 --package ajv-formats@3 ajv compile --spec=draft2020 --strict=true -c ajv-formats -s specs/011-shared-action-authority/contracts/action-contract.schema.json
```

Repository CI should ultimately use pinned dev dependencies rather than `npx --yes`. OpenAPI operations that execute or prepare an action must contain matching `x-ever-now-action-id`, `x-ever-now-action-version`, and `x-ever-now-surface-mode`. Generated MCP/assistant/web/worker/admin artifacts must record the same registry digest, and local legal composition must drift-check against Feature 012.

## 6. Minimal conformance fixture

Register two test actions:

| Fixture | Surfaces | Expected |
|---|---|---|
| `fixture.rename_subject` | web/REST/MCP/admin execute where capability permits; assistant when enabled; worker forbidden | Same result, event, audit, and idempotency behavior |
| `fixture.commit_money` | web/REST/MCP execute with authority; assistant prepare-only; admin/worker forbidden | Assistant creates human continuation; executable surfaces require mandate/cap/approval |
| `fixture.release_due` | worker execute; every external/admin surface forbidden; `internal_only=true` | Authenticated worker dispatches once; external probes never enter handler |

For equivalent authority, normalize presentation-only metadata and assert equality of:

- action/version/manifest digest;
- canonical request hash and full fingerprint;
- resolved actor/subject/operator/legal/funding roles;
- domain facts and effect count;
- stable problem code/status/retry class;
- audit and notification-intent dedupe references.

The negative fixture must prove a forbidden or prepare-only surface never reaches its handler, and schema compilation must reject any internal-only manifest that exposes an external surface.

## 7. Credential and policy smoke test

Use test-only helpers; never print raw credentials in CI logs.

1. Create an operator and current human session through Feature 007 fixtures.
2. Assert the authority issue/rotate/revoke/policy/approval endpoints return the typed Feature 007 dependency gate while OWN-08 is open; prove a fabricated header/body claim cannot satisfy it.
3. After OWN-08 closes and the ratified proof seam exists, create one operator policy version with two delegated credential families and explicit expiry.
4. Issue each secret once; retain it only in process memory for the test; assert the database contains hash/prefix/last-four but no raw value.
5. Give key A an allowed target and key B a denied target; assert strict intersection.
6. Race both keys against one aggregate bound; assert conservation.
7. Rotate A and revoke B; assert old/superseded/revoked versions cannot start new work.
8. Resume a transferable pending continuation with the new A version only after reauthorization; assert historical audit still attributes the old initiating version.

## 8. Idempotency and ambiguity smoke test

For every write action class:

```text
first request -> one action run
same key + same canonical input -> stored safe replay
same key + changed input -> stable idempotency conflict
crash before external call -> worker resumes one operation
crash after external call before acknowledgement -> provider truth resolves one operation
attempt A starts only while stored A-1 < max_attempts
backoff[A-1] read only while A < max_attempts; A == max_attempts -> exhausted
unknown provider outcome -> reconciliation under same key, never blind reinvocation
```

Count domain rows, ledger entries, payment operations, outbox facts, accounts, appeals, reservations, and logical notification intents. Each applicable logical effect must remain one. Do not “fix” ambiguity by starting a new payment/action.

## 9. Signed-out acquisition browser scenario

Use Playwright and test provider seams; no agent enters card details manually.

1. Submit the signed-out payment step for an existing canonical mailbox.
2. Assert no provider charge/payment operation starts, no account is created, and a neutral login continuation is rendered.
3. Submit the same flow for an unknown mailbox before settlement.
4. With DEP-010-01 open, assert neutral `feature_dependency_unavailable`, zero account/provider/evidence, and current Feature 010 T075 rejection. After the private-port fixture is enabled, assert the namespace uses only Feature 007's internally resolved IDs plus the private port's deterministic key—not e-mail/browser selectors.
5. Deliver successful settlement twice. The owning account-birth transaction must create account+proof+one durable source event; crash the Feature 011 consumer before and after commit and run reconciliation.
6. Assert one account, one binding, one consumed event, and one non-authoritative evidence row; the namespace is unchanged. Known mailbox has zero event/evidence/provider operations.
7. Deliver a failed/expired settlement and assert no account exists.
8. Exercise only Feature 007's clean GET/empty-form POST. Assert private operations validate/resolve; current T075 remains rejected; only the future private port fixture may reach typed downstream ports once. Assert coarse neutral private/no-store status and no raw token/grant/intent/provider ID.
9. Negatively probe `POST /v1/action-continuations/{continuationId}/resume`, `GET /v1/action-runs/{actionRunId}`, and its SSE route without a current principal and with mailbox token/grant, caller Idempotency-Key, legal-challenge, agent, operator, and private-caller substitutions. Every probe must fail before lookup/effect; no signed-out identifier/status stream exists. The authenticated continuation route remains usable only after current-principal reauthorization.

An invalid presented session/key must yield authentication failure rather than anonymous acquisition.

## 10. Post-slot boundary scenario

Use DB time and a Feature 012 snapshot with exact D79 policy/disclosure. Prove 7h59m59s gets 2h and exactly 8h/12h get 24h. Refusal/appeal call exact operations, but target refusal stays disabled until Feature 007's candidate v2 replaces `resolveSlotLegacyDisabled` with `legacyResolvePurchasedTimeDisabled`; the incompatible preserve-200 v1 stays evidence only. Appeal decision stays disabled until Feature 012 replaces stale `remedy_review_required` with `risk_review_required`; accepting either spelling as an alias fails. Every post-win action stays disabled until Feature 015 publishes reciprocal `PostWinActionHandlerPort.handlePurchasedTimeAction` with the exact purchased-time-action v1 input, caller transaction/lock token, no network I/O, versioned decision/event/optional Feature 010 command result, D87 evidence shape, and D82 exact authority in place of the current generic staff gate; it must never call a Feature 011 state writer.

Authenticate refusal as the current legal buyer/delegate, then repeat with only a body buyer id, Feature 007 login/continuation token or grant, payment/action continuation, private-web-caller credential, and agent/operator assertion. Every negative must fail before domain/refund mutation; mailbox continuation authority never becomes post-purchase dispute authority.

```text
db_now < end_at                     -> buyer refusal ineligible
db_now == end_at                    -> buyer refusal eligible
end_at < db_now < response_deadline -> buyer refusal immediately selects refund
db_now == response_deadline         -> refusal closed; silence due release eligible
refund durable                      -> D78 full charge including buyer fee + one refusal count; seller can appeal; refund unchanged
D87 evidence text/link submitted    -> URL-as-given + DB time + unverified; no upload/fetch/blob/scan
D109 evidence file id submitted     -> Feature 027 upload id by value, unverified; no bytes, no locator (after approval)
evidence-read scope only            -> may read assertion; cannot rule appeal or issue refund
escrow-rule scope only              -> may rule without evidence access; cannot issue refund
```

Race refusal/release through Feature 015. Assert one decision, D77 Connect positive and facilitated permanent mode-naming refusal before provider I/O, D78 count with null suspension threshold/no appeal money, D87/D109 evidence (free text and links, plus Feature 027 upload ids on seller appeal evidence after approval), and D82 separate read/rule capability gates including the manifest-declared Feature 015 evidence-context conditional grant. `POST /v1/slots/{id}/resolve` must always return private/no-store 410 and change zero domain/money/ledger/outbox/reputation/audit/notification rows.

## 10a. D88 retired-handle authority scenario

Keep the Feature 007 handler dependency disabled first and prove `identity.handle.release_retired@1` returns `feature_dependency_unavailable`. Then use a reciprocal fixture and assert:

1. Public retired lookup is reason-free 410 and the exact handle is absent from every sitemap; reserved/unclaimed remains indistinguishable 404.
2. Only admin plus a live target-bound `staff.handle_retired.release` grant may dispatch the fixed Feature 007 port. `staff.account.suspend`, moderation, refund, evidence-review, escrow-rule, and scope-management grants all fail and produce a persistable denial audit.
3. The transaction locks/revalidates capability and exact retired-handle generation, consumes required idempotency, compare-and-sets once, and records acting account, grant ID/scope, target digest, prior/result generation, outcome, correlation, and DB time. Revoke-vs-release and duplicate races have one winner/effect.
4. Worker/timer/bulk/body-actor/login/continuation attempts and `identity.handle.release_reserved` fail before handle mutation. Release selects no recipient.
5. An ordinary later allocation gets the name only; account/profile/history/feedback/rank/sales/verification/claims/sessions/credentials from the retired holder remain disjoint. A mutation that copies any field fails the control.

## 11. Error-precedence table test

Generate pairwise and selected multi-failure cases in this order:

```text
transport/credential ambiguity
contract/version
transaction + locked credential/capability/policy currentness
surface/principal/capability/scope/operator/subject/target authority + denial attempt/audit persistence
idempotency replay/conflict/pending
locked existence/business context
legal challenge
approval
cap/reservation
handler/dependency
```

Invoke each case through all six adapters where the manifest permits and assert the same normalized problem. A legal case must preserve Feature 012's exact problem code and challenge. An unauthorized request must not learn cap headroom, legal status, mailbox existence, private target existence, business eligibility, or staff capability inventory.

## 12. D64 realtime and money-state scenario

Drive a payment action through `pending` provider truth, `succeeded` provider truth, and `applied` application state. Assert every status representation preserves Feature 010's orthogonal enums and a database `as_of_sequence`/`as_of_time`. Connect to `GET /v1/action-runs/{actionRunId}/events`, disconnect after a known event ID, commit another transition, and resume:

- authentication and action-run authorization are rechecked at connect and resume;
- staff capability/resource authorization is identical for SSE and polling;
- every private success/error carries `Cache-Control: private, no-store`;
- duplicate delivery dedupes by run/source sequence and ordering remains monotonic;
- worker restart republishes the committed outbox event without inventing a state;
- an unavailable/expired cursor produces the documented authoritative polling fallback;
- no method/body/event on the projection route can execute an action or mutate state.
- a signed-out mailbox holder receives neither `actionRunId` nor an SSE cursor and can observe only Feature 007's coarse clean-route state.

## 13. Scale and concurrency run

Seed D24 first, then independently assert `>=100,000` rows in every FR-070 relation and each idempotency namespace. A combined total fails.

```powershell
cargo run -p ever-now-admin -- seed --scale 100000 --seed 11011
# Planned harness name; implement under tools/ and wire through just/CI.
node tools/measure-actions.mjs --seed 11011 --concurrency 32
```

The report must include:

- git/build SHA, schema/registry digest, seed, and each named relation/namespace count;
- machine/Postgres configuration;
- latency distribution, throughput, errors, lock waits/deadlocks/retries;
- `EXPLAIN (ANALYZE, BUFFERS)` for hot credential, both namespaces, account-created inbox/evidence, denial attempt/audit, policy/reservation, due/fenced retry, delivery, and projection-outbox queries;
- before/after dispatcher overhead;
- injected control result after an index/budget is deliberately violated.

Do not claim a numeric performance pass until OWN-07 supplies budgets.

## 14. Migration and rollback rehearsal

Rehearse against four real-Postgres states: empty schema, previous release schema, interrupted partial backfill, and current populated schema.

```text
apply additive migrations
restart during backfill
resume by cursor and verify no invented attribution
run observe mismatch report
enable read/non-money enforcement
verify no direct mutation path
roll back to compatible dispatcher or fail affected writes closed
verify pending provider/notification continuations still progress
verify projection outbox resumes or clients fall back to authoritative polling
verify new audit/authority data remains readable and intact
```

Never edit an applied migration, delete Feature 011 data, or use rollback to restore a direct legacy handler.

## 15. Completion command set

The implementation is not complete until the repository provides/passes equivalent pinned commands for:

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
pnpm dlx @biomejs/biome@2.5.11 check --files-ignore-unknown=true specs/011-shared-action-authority
pnpm typecheck
pnpm test
pnpm playwright test
Push-Location specs/011-shared-action-authority
npx --yes '@redocly/cli@2.12.2' lint contracts/openapi.yaml --format=stylish
Pop-Location
node tools/check-action-contracts.mjs --self-test
node tools/check-action-bypass.mjs --self-test
node tools/measure-actions.mjs --seed 11011 --concurrency 32
```

Before commands, finalize every tracked report and commit one candidate SHA. Run the pinned suite from a clean checkout of that exact SHA, publish only an immutable `action-authority-evidence-<full-sha>` artifact with source/file/command/result manifest, and verify HEAD plus clean state remain unchanged. Any tracked-byte change requires a fresh run. Also inspect product/counsel/dependency status, traceability, migration/registry, shadow report, and rollback proof. A skipped/cancelled database/browser/mutation/per-relation-scale gate is not a pass.

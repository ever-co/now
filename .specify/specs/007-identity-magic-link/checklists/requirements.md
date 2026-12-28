# Requirements Quality Checklist: Feature 007 Identity/Auth

**Purpose**: Independent requirements-quality review of the corrected specification, plan, model,
contract, tasks, and quickstart.
**Feature**: [spec.md](../spec.md)
**Review Ownership**: Reviewer-owned. A checked marker means the requirement-quality criterion was reviewed and
satisfied; it does not mean implementation is done or a ruling was made. Ruling status is tracked
separately below, so a correctly documented/gated uncertainty may satisfy a quality criterion while its
decision remains unresolved and release-blocking.

## Decision Status *(not implementation or checklist markers)*

| Decision | Status | Release effect |
|---|---|---|
| GATE-001 | Target account birth ruled; legacy disposition unresolved | Payment-only birth is fixed to Feature 010 `kind=capture` authenticated success plus Feature 012 reciprocal correlations and `pending->applied`; pre-feature eligibility/disposition still blocks cutover |
| GATE-002 | Unresolved | Verification binding mode cannot activate |
| GATE-003 | Target ruled; legacy disposition unresolved | Neutral signed-out continuation is fixed; pre-cutover exposure inventory/disposition still blocks cutover |
| GATE-004 | Unresolved | Alias plus legacy-address/collision policy cannot activate |
| GATE-005 | Unresolved | Link/binding/web-intent/action-intent/continuation-resume/session retention, key, and provider deletion bounds cannot activate |
| GATE-006 | Unresolved | Admission caps/windows and trusted-source policy cannot activate |
| GATE-007 | Unresolved | Handle grammar/reserved registry cannot activate |

- **Note (D105)**: the GATE-001 row's "Target account birth ruled" and "Payment-only birth is fixed" are SPEC's reading of the payment-creates-the-account ruling, not the ruling's words, which say an account is created after payment and do not say payment is the only way or that a sign-in link may not create one (D105 binding constraint 1). Whether a sign-in link may create an account is **OPEN**, so GATE-001 also blocks on that question, beside the legacy disposition; see the D105 notes beside `spec.md` FR-014 and GATE-001.

## Product Boundary and Source Law

- [ ] CHK001 D12's adopted behavior is separated from research proposals and engineering defaults.
- [ ] CHK002 Identity is core while delivery remains behind `Notifier`; D13 hosted Novu+active-primary Resend is exact for Ever Now-hosted production, direct Resend/provider imports in auth are forbidden, and the compose-local maildrop does not add a service.
- [ ] CHK003 Agent API keys/capability scopes are clearly excluded from this feature without erasing D12's later obligation.
- [ ] CHK004 Password, social OAuth, passkeys, recovery, e-mail change, and staff RBAC scope boundaries are explicit.
- [ ] CHK005 Current implementation evidence is never used as proof that a requirement is complete.
- [ ] CHK006 The ruled payment-only account-birth target supersedes current verified-login birth; exact settled provider/ledger source remains a visible Feature 009/010 dependency and no magic-link path can create an unknown account.
  - **Note (D105)**: "The ruled payment-only account-birth target supersedes current verified-login birth" and "no magic-link path can create an unknown account" are SPEC's reading, not the ruling's words, which say an account is created after payment (D105 binding constraint 1). Whether a sign-in link may create an account is **OPEN**, so this item is not checked against that reading until it is decided; see the D105 note beside `spec.md` FR-014.
- [ ] CHK007 The cross-device-code research promise versus link-only implementation is an explicit approval gate.
- [ ] CHK008 Guest-money cutover is treated as ownership/money policy, not as a flag-only technical change.
- [ ] CHK009 Handle payment/soft-hold/grammar/reserved-registry conflicts are visible decisions.
- [ ] CHK010 Production mail absence is named as a launch dependency rather than hidden behind the outbox.

## User Scenarios and Independent Testability

- [ ] CHK011 Each P1 story delivers an independently testable trust capability.
- [ ] CHK012 US1 specifies exact HTTP/token/mail outcomes, post-lock DB-clock ordering, and prior browser-held binding before same-browser issuance.
- [ ] CHK013 US2 specifies scanner-safe GET/POST, target-mailbox consent, fixed prior-round-trip binding, lost-response and A→B races, URL secrecy, existing-account consume, pure-login unknown `account_required` with zero continuation, acquisition-linked frozen-intent continuation, and exact mailbox authority: immutable snapshots, conditional DB-expiry handoff/header stripping, purpose-separated cookie, clean GET/empty-form POST, private API, coarse no-id states, and neutral oracle. Resume is explicitly blocked until Feature 010 owns exact `F010-IDENTITY-CONTINUATION-PORT-v1` with the two operation names, three authority-resolution inputs, private caller, and downstream-derived tuple/key; current T075 and every signature mismatch are negatives, and no account/session/operator substitution is permitted.
  - **Note (D105)**: the "pure-login unknown `account_required`" clause and the "acquisition-linked frozen-intent continuation" clause (whose verification creates no account before settlement) are the reading D105 binding constraint 1 flags. Whether a sign-in link may create an account is **OPEN**, so neither clause is checked until it is decided; see the D105 note beside `spec.md` FR-014, which holds all of FR-014 until then.
- [ ] CHK014 US3 specifies both directions of handle races and session-pinned ownership.
- [ ] CHK015 US4 distinguishes compatibility and launch process-level evidence.
- [ ] CHK016 US4 requires positive authenticated actions; signed-out acquisition existing/new mailbox-neutral 202 with at most one bounded intent plus permitted notification-outbox/mail effect and zero payment-provider checkout/charge, direct domain, or ledger effect; post-purchase buyer-refusal and seller-appeal reject signed-out/body-actor/login-token/continuation-authority with 401 zero mutation and require the matching persisted current session for their distinct 202 contracts; staff appeal decision requires an audited capability and has no direct money effect; legacy `/resolve` is reason-free 410 only.
- [ ] CHK017 US5 makes both usable app+Postgres self-host credential issuance/retrieval and the sole human-entry D13
  production adapter independent P1 outcomes; eligible-account session consume is explicit, while fresh unknown-mailbox onboarding remains blocked on Features 009/010/012. US6 separately defines P2 scale, retention,
  observability, and credential-leakage completion; POSIX filesystem acceptance is scoped to Linux/
  WSL2 Linux storage while native Windows remains a client/test runner unless an ACL-safe equivalent ships.
  - **Note (D105)**: "fresh unknown-mailbox onboarding remains blocked on Features 009/010/012" states the reading D105 binding constraint 1 flags: that a new mailbox can reach an account only through the paid flow. Whether a sign-in link may create an account is **OPEN**, so that clause is not checked against that reading until it is decided; see the D105 note beside `spec.md` FR-014.
- [ ] CHK018 Every absence/refusal assertion has a known-good control per Constitution VII.
- [ ] CHK019 Security-critical Postgres tests are required to fail setup rather than skip/pass.
- [ ] CHK020 Browser proof covers the externally booted configuration rather than only mutated in-memory state.

## Admission Correctness

- [ ] CHK021 The exact shared base e-mail grammar/canonical bytes and provider-alias non-assumption are unambiguous.
- [ ] CHK022 Atomicity spans provider/source/address scopes, token, and mail in one transaction.
- [ ] CHK023 The exact configured cap is stated under multi-pool/reversed-acquire concurrency; the locked policy head is the sole limit/window source and policy-only same-digest overlap cannot double-count one request.
- [ ] CHK024 Locks precede one reused PostgreSQL `clock_timestamp()` sample for windows, retry, creation, expiry, consume, revoke, and session writes; pre-lock transaction/statement time is forbidden.
- [ ] CHK025 Stable de-duplicated scope lock ordering, unique `(scope_id,admission_id)` events, and all-scope rollback requirements are explicit.
- [ ] CHK026 The trusted proxy/source boundary defines strict right-to-left chain selection, malformed/conflicting fail-closed behavior, IPv4-mapped normalization, approved IPv6 address/prefix keying, and forbids spoofable forwarded identity.
- [ ] CHK027 Global/provider protection is layered and not presented as the sole attacker-consumable quota.
- [ ] CHK028 Active admission work is bounded independently of total login-token history.
- [ ] CHK029 Retry behavior includes stable code, account-neutral copy, DB instant, seconds, and `Retry-After`.
- [ ] CHK030 Known and unknown accounts share success/refusal schema and account-neutral work path.
- [ ] CHK031 DB-owned policy/digest transitions persist complete old/new values, conservatively apply
  both with one shared history for policy-only overlap and distinct histories for digest-only overlap,
  bind monotonic immutable ids/generations/fingerprints to an exact active/previous issuer projection,
  reject overlap/K3/missing/extra/reuse/mismatch, retain predecessor through transition+history horizon, and use a no-issuance legacy drain
  without inventing final ruled values or resetting unmodeled budgets.
- [ ] CHK032 Rolling-window boundary/retry tests reverse transaction start/acquire order at each old/new oldest-event expiry without duplicate insertion or stale-time over-admission.

## Credential and Session Safety

- [ ] CHK033 Login/session entropy, CSPRNG source, hashing, and purpose are explicit.
- [ ] CHK034 Same-token existing-account verification has one winner; pure-login unknown consumes only its token and yields `account_required` with zero continuation; distinct acquisition tokens for one frozen action yield no account/proof/session and exactly one bounded continuation; only qualifying capture with exact Feature 010/012 correlations creates account/proof before ordinary login, all using post-lock DB time.
  - **Note (D105)**: "pure-login unknown consumes only its token and yields `account_required`", "distinct acquisition tokens for one frozen action yield no account/proof/session" and "only qualifying capture with exact Feature 010/012 correlations creates account/proof" are the reading D105 binding constraint 1 flags. Whether a sign-in link may create an account is **OPEN**, so those clauses are not checked until it is decided; see the D105 note beside `spec.md` FR-014.
- [ ] CHK035 Unknown/malformed/expired/consumed link states share one public failure.
- [ ] CHK036 Unknown/expired/revoked sessions share one unauthenticated result.
- [ ] CHK037 Presented dead or single malformed sessions are forbidden from guest demotion in both postures; only canonical-dead verification uses the explicit establishment exception.
- [ ] CHK038 Raw duplicate/equal/different/folded credential fields and both shapes are 400 before lookup; the web edge also rejects session-cookie+header cross-hop ambiguity without strip/merge/overwrite, while exact header-only public API grammar and malformed-401 behavior are fixed.
- [ ] CHK039 Session, issuance-binding, and sealed-intent cookie paths/attributes, issuance-persisted
  nonce hash and different-browser failure, exact reconstructible Node Web Crypto AES-GCM header/AAD/
  parser, exact DB-instant absolute expiry formula with separate conservative cookie Max-Age,
  pre-seal inspect order plus every-render/POST DB `inspected_at < intent_expires_at <= token_expires_at`
  revalidation without app time, origin-posture+exact shared-vector `origin-v1` byte binding, audience binding, retained-key K1→K2→K3 lifecycle, and bounded ring-full
  refusal plus exact 116..1407 grant wire bounds/edge vectors (including rejection of 106..115), deployed `__Host-`/loopback names, raw duplicate cookie-toss handling, prior no-JS echo,
  lost-response safety, and GATE-002 fixed-binding multiple-request indexed supersession are complete.
  Continuation authority separately uses the exact deployed/loopback cookie and purpose/path AAD,
  immutable DB-clipped expiry, conditional canonical verify handoff plus BFF strip/seal/conservative-Max-Age,
  clean scanner-safe `/login/continue` GET and exact empty-form same-origin
  POST, mode binding, private status/resume calls, cross-purpose/duplicate/tamper refusal, four coarse
  states, and no raw intent/provider id.
- [ ] CHK040 Deployed origin/proxy behavior and shared `origin-v1` vectors are exact, including 9..914 bytes accepted, below 9 rejected, and 915 refused so the fixed login-link line is <=998 octets without folding; local HTTP also proves effective listener/publication loopback and rejects wildcard/nonloopback/other-interface reachability because URL/DNS alone is insufficient.
- [ ] CHK041 Every cookie-authenticated mutation raw-parses exactly one canonical configured Origin with no Referer/forwarded fallback and exact route content type before body/credential/forwarding; missing/null/duplicate/folded/malformed, foreign, and undeclared-content-type outcomes are exact private-no-store zero-mutation 400/403 while same-origin urlencoded no-JS forms work.
- [ ] CHK042 Auth and private responses have explicit no-store/private-no-store requirements.
- [ ] CHK043 Logout success requires confirmed idempotent DB revocation plus cookie clear; API failure retains the exact host-only HttpOnly session bearer for retry, clears intent, reports unconfirmed, and blocks token consume/account switch until confirmed revocation clears the cookie.
- [ ] CHK044 Safe redirect/`next` behavior is preserved in the end-to-end test boundary.

## Account, Handle, and Launch Authorization

- [ ] CHK045 Target account proof uses one real Feature 010 `kind=capture` operation plus authenticated `provider_outcome_state=succeeded` observation, `application_state pending->applied`, and exact reciprocal operation/subject/money/entity/principal/Feature-012 receipt/package/action correlations behind the sole hardened function. Direct writes are revoked; setup/authorize/pending/ambiguous/simulated/caller-asserted/crossed facts fail; protected real-rail and known-mailbox no-charge controls are mandatory.
  - **Note (D105)**: that target account proof is a qualifying capture (and nothing else a new account can present) is the capture-only proof rule of `spec.md` FR-023, which rests on the reading D105 binding constraint 1 flags. Whether a sign-in link may create an account is **OPEN**, so this item is not checked against that reading until it is decided; see the D105 notes beside `spec.md` FR-023 and FR-014.
- [ ] CHK046 Handle cardinality plus account/kind/handle composite proof FKs, one-of real payment/hold/decision evidence, status/expiry validation, hardened writer, and direct-insert/race constraints are explicit.
- [ ] CHK047 Final handle grammar and canonical reserved registry are approval-gated rather than silently chosen, cover Rust/Solid/production-server runtime copies, and reserve every root static/application route.
- [ ] CHK048 Handle allocation/payment/soft-hold/grandfather evidence is approval-gated, typed to real source rows, account/kind/handle matched, live/settled as applicable, and cannot be forged or bypassed by direct claim/DTO/SQL.
- [ ] CHK049 Protected actions derive identity from a session linearized in the same transaction as mutation and address body spoof/revoke races.
- [ ] CHK050 Normative OpenAPI `x-money-route-policy` and the generated default-deny inventories preserve the v1 incompatible baseline and require exact v2 refusal/appeal/decision/legacy-resolve routes with per-route request, operation, success/status, ownership, and effect semantics. Signed-out acquisition stays neutral 202; buyer refusal and seller appeal require matching current sessions; staff decision requires the audited capability and no direct money; legacy `/resolve` is reason-free 410. Mixed generations, new unclassified writes, and upload-capable evidence fail closed.
- [ ] CHK051 Public reads/login/no-walled-garden surfaces remain anonymous under launch posture.
- [ ] CHK052 Staff/dispute and `delivery_unknown` manual resolution remain closed with no HTTP/CLI/direct-SQL surface when no staff authorization model exists.
- [ ] CHK053 Auth posture exact-parses only `0`/`1`, fails deployed unset/nonexact values, is boot-time/diagnostic/separately tested, and defaults absent only in exact local compose.
- [ ] CHK054 Production requires flag `1` agreeing with a capability-aware transactional guest-write close/epoch across API, timer, auction, settlement, retry, and outbox workers; acquisition pauses, every pre-epoch derivation/lease drains or is durably classified, final effects recheck the gate, and only then is exposure audited without inferred ownership.

## Delivery, Dev Door, Retention, and Operations

- [ ] CHK055 Queued/hosted links and pre-redaction backup/restore media are honestly classified as credential material.
- [ ] CHK056 Credential delivery uses one exact versioned RFC-9180 suite/info/AAD wire format with shared Rust/Node `origin-v1` posture/length/bytes, seal-only issuer/public-key access, immutable-id bounded retained HPKE/recipient-digest keys across K1→K2→K3, ring-full refusal without eviction, constant-time canonical `to_email` HMAC verification before open/send, fail-closed parsing, and redaction, resolving the prior false “no raw token in DB” claim.
- [ ] CHK057 Sender/bootstrap roles include exact active/previous admission keys, NOLOGIN ownership of only auth plus four touched public tables, NOINHERIT explicit-SET-ROLE migration, fixed-id temporary bootstrap function with bound exact-base64url password/server-side quoting and injection controls, redacted probe CLI, hardened functions, legacy backend+prepared-xact drain, typed provider runtime-delivery trigger/status-only versus non-triggering audit/delete roles, durable exact-byte DB-UNIQUE Novu subscriber/transaction/attempt identities, an exact prewrite/partial/full-write/HTTP/idempotency transition matrix that never allocates a new key after ambiguity, automatic-only reconciliation/expiry with no manual route, recipient HMAC, final lock/recheck/post-wait-DB-time `provider_started` guard, isolated no-webhook Novu, tracking-off Resend, and staging proof against an explicitly eligible synthetic account/typed proof fixture with zero live payment/card/provider operation. Pre-provider legacy migration suppression uses the distinct checked `legacy_migration_suppressed_invalid` resolution and never claims provider evidence.
  Retry-bound detail: The signed backoff length is count-1; attached outbox/attempt count+due fields are equal; every external call/replay increments a never-refunded `provider_invocations_started`; outcome k schedules only backoff[k-1] when k<count; count 1/empty and final-invocation no-array-access/exhausted-reconciliation cases are explicit.
- [ ] CHK058 Effective listener/publication loopback plus public proxy dev-door exposure is closed; private sink proves deterministic launch E2E, and maildrop exact bytes use preferred unnamed or one journaled deterministic temp, post-fsync final DB lifetime/`provider_started` guard, atomic no-replace/EEXIST/link-fallback adoption, repeated-crash/slow-fsync expiry/barrier controls, and at most final+one known temp name in 0700/0600 storage before hosted Novu/Resend redacted staging proof.
- [ ] CHK059 Link/binding epoch/useful minimum/cookie terminal policy, grant/web-intent/identity-continuation-action-intent/continuation-resume capability/HPKE/recipient key horizons/ring, session/admission/token/ciphertext/maildrop/outbox/attempt/provider durations, per-provider-object expiry anchor/maximum/deletion/evidence/proof/verifier, and credential-bearing backup media maximum/destruction/evidence/verifier identity remain GATE-005 gates in one fixed-path canonical signed append-only retention-policy artifact. Continuation cancel/expiry affects only unexecuted action intents; external-started/unapplied results block terminalization until authoritative reconciliation plus application/compensation. Resume authority is clipped to immutable signed-policy-id/generation/digest+TTL and token/continuation/intent/binding snapshots, cannot extend, and becomes unavailable before token detach. Evidence must match its journaled id/digest/max-age and strict destruction/provider-deletion proof schemas/trust/time/media bindings; bounded cleanup defines non-cascading nullable FKs, exact correlation, shared lock order, every TTL permutation, and interrupted resume without losing a longer-lived fact.
- [ ] CHK060 Cleanup is batched, restartable, idempotent, boundary-safe, and observable.
- [ ] CHK061 Metrics cover admission/refusal/mail/session/cleanup/posture without PII or cardinality leaks.
- [ ] CHK062 One-million-row admission/cleanup/live-binding plans and 1,000-distinct-source capacity evidence are required against a pre-run budget; every qualifying performance and E2E run also records the same deterministic power-law corpus with >=100,000 profiles, rank claims, tags, and bids. Small/post-hoc results or changed corpus cannot replace them.
- [ ] CHK063 No new required service is introduced; the one pinned permissive `hpke` 0.14.0 library is independently license/advisory/feature reviewed and gated. Linux/WSL2 app+Postgres uses a kernel-released advisory lock plus atomic-no-replace manifest/nonce/file credentials, crash-safe append-only rotation, exact safe role-DDL mechanism, exact roles/keys and touched ownership, internal default/loopback diagnostics, a public-router-absent internal listener plus rotating file-projected private-web-caller capability, effective listener proof, and no-clobber maildrop. Fresh pre-chain metadata is exact/catalog-empty only; existing volumes consume signed identity/chain-bound migration evidence and use backup-gated import/generated authority/full backend+prepared-xact drain/owner rollback. Partial/stale-lock/lost/replaced/wrong-role/public/import and native-Windows overclaims fail.

## API Contract Quality

- [ ] CHK064 Public auth and money-route operations have exact success/202/400/401/403/409/410/422/503, posture, bounded-continuation, and direct-effect non-mutation contracts in `contracts/openapi.yaml`; the four private caller operations exist only in internal-server `contracts/openapi-internal.yaml`, and public client generation cannot discover them.
- [ ] CHK065 Login and every signed-out acquisition route expose the same neutral 429 body plus required integer DB-derived `Retry-After` and private/no-store header, with known/new parity, correct precedence and zero mutation.
- [ ] CHK066 Verification/session/account/handle schemas mark raw bearer fields `x-sensitive`, full e-mail fields `x-pii`, and all private responses/caching posture.
- [ ] CHK067 Raw credential ambiguity, malformed/dead credential, no-live-session, account-switch, handle, and staff/manual-resolution-closed classes are distinct stable machine outcomes.
- [ ] CHK068 Handle response statuses distinguish conflict from invalid grammar.
- [ ] CHK069 OpenAPI approval-gated behavior is labelled without pretending it is implemented.
- [ ] CHK070 OpenAPI schemas reject unknown fields where the Rust DTO does.
- [ ] CHK071 The contract is valid OpenAPI 3.1 and passes the pinned linter without warnings.
- [ ] CHK072 OpenAPI, normative money overlay, generated route inventory, assembled router, and API docs drift checking is mandatory and new mutations fail closed.

## CI and Evidence Integrity

- [ ] CHK073 Two postures use separate databases/processes and exact explicit `0`/`1`, both loading and recording the same deterministic >=100k-each profile/rank-claim/tag/bid corpus without actor-fixture semantic drift; invalid/unset deployed controls fail.
- [ ] CHK074 Launch posture boots release Rust binaries plus the production web artifact from the exact checkout.
- [ ] CHK075 Helpers require an explicit actor with no default/auto-login; guest is credential-free and proves no session/account/handle mint, while buyer/seller use explicit fixtures.
- [ ] CHK076 `forbidOnly`, zero retries, independent reviewed/versioned posture ID+actor manifests/digests, executed-result exact-ID/count/actor validation, one terminal pass per instance, zero skipped/empty/root errors, and manifest-derived `N`-pass/`N-1`-fail/listed-only/skip/loop-ID/unchanged-ID guest→authenticated controls prevent partial-suite, semantic-actor, or manifest+report-shrink green.
- [ ] CHK077 Every secret-bearing child has console-suppressed local stdout/stderr capture; posture evidence/captures remain local until the actual-run secret registry plus separate canaries pass. Only then are approved files copied to `always()` upload; contamination emits/uploads only a credential-free summary, and a child stdout/stderr bearer-leak control never reaches remote console or artifacts.
- [ ] CHK078 Partial E2E startup failure has a cleanup requirement.
- [ ] CHK079 Cancelled/superseded runs are explicitly excluded from final evidence.
- [ ] CHK080 Scanning receives a never-printed registry of every actual issued/observed raw token/session/request-binding-grant/web-intent/continuation-authority/private-web-caller/full synthetic e-mail plus separate generated canaries, detects exact bytes and URL/query/header/JSON/cookie/stdout/stderr contexts, permits only schema-qualified named hash fields (no blanket 64-hex), fails on an unlabeled non-canary run bearer, reports only class/count, and covers referrer/history/HTML/access logs/artifacts.

## Documentation and Traceability

- [ ] CHK081 Requirements cover current roadmap/architecture/API/E2E documentation overstatements.
- [ ] CHK082 Every FR-001..FR-059 maps to one or more tasks below.
- [ ] CHK083 Every SC-001..SC-019 maps to an executable task/evidence artifact.
- [ ] CHK084 Approval gates map to blocking task dependencies and are individually marked ruled, partially ruled, or unresolved; remaining portions stay release-blocking while checklist boxes assess package quality, not ruling status.
- [ ] CHK085 Quickstart uses isolated synthetic data and never instructs use of real credentials/card data.
- [ ] CHK086 Data model, plan, contract, tasks, and quickstart use consistent names/statuses, including Feature-007-only continuation ownership, pure-login zero-continuation, action-intent terminalization, and `ever-now-continuation-authority-v1` snapshots/handoff/carrier/TTL/binding/route/coarse-state/idempotency. Feature 010 must own exact `F010-IDENTITY-CONTINUATION-PORT-v1`, operations `getIdentityBoundActionStatus`/`resumeIdentityBoundAction`, three-field Feature-007 authority input, private caller, and downstream-derived tuple/key; current T075 and every mismatch are forbidden. Feature 011 keeps public `resumeActionContinuation` authenticated-only and mailbox flow uses only Feature 007's clean-cookie/private-operation port.
- [ ] CHK087 No task edits historical migrations or infers ownership; the real migration runner enforces its five strict migration/trust/retention JSON schemas, while the provider audit controller separately enforces the sixth strict `provider-deletion-proof.schema.json`. The runner uses a fixed release-rooted append-only trust store, freshness bounds, detached Ed25519 envelope, exact DB identity/chain and backup/rehearsal/inventory/no-egress/media/owner/rollback/purge plus destruction-proof fields before lock, then revalidates and atomically reserves UNIQUE evidence under lock before application mutation. Concurrent/replayed/unknown/revoked/self-supplied/replaced/forked/downgraded/noncanonical/bad input refuses. Disposable CI has no attestation/bypass and uses only the same globally locked catalog-empty fresh provenance; existing volumes use registered metadata DDL, import, exact ownership handoff/full backend+prepared-xact drain.
- [ ] CHK088 Final documentation reconciliation occurs after proof, not before.
- [ ] CHK089 Root `specs/007-identity-magic-link/**` is the sole canonical discovery result; retained legacy `.specify` bytes have the exact same file set and canonical-derived content with only the declared repository-link depth projection, and the validator's known-bad canonical omission is proven to fail.
- [ ] CHK090 The v1 route inventory remains executable incompatibility evidence while exact v2 refusal, appeal, appeal-decision, and 410-only legacy-resolve contracts are reciprocal; mixed generations fail before publication.
- [ ] CHK091 The continuation descriptor, fixtures, code task, and reciprocal drift gate pin the same identifier, two operations, three authority inputs, caller, derived tuple/key, and coarse statuses; T075 and one-field/caller/operation mutations fail.
- [ ] CHK092 Qualifying capture creates a typed source event with unique source id and exact capture/provider/application/account/proof/payment/legal correlations in the account/proof transaction; 32-way delivery and both crash boundaries prove exactly once.
- [ ] CHK093 The exact launch manifest path lists six distinct full post-capture route lifecycles and the aggregator proves each selected, executed, and passed on the exact candidate SHA without actor/posture substitution.
- [ ] CHK094 Feature 008 evidence composition validates the exact external schema id, complete bundle/checksums, exact-success jobs, and applies the strict committed JSON-pointer mutation matrix for wrong SHA/schema, all non-success terminal/pending/retried/absent states, missing report, zero selection/execution, mismatch, and route omission; self-reported outcomes cannot pass.
- [ ] CHK095 Public OpenAPI has no private operation path and internal OpenAPI has only the internal server; both lint without warnings, have an empty path intersection, and public client/docs generation cannot consume the internal file.
- [ ] CHK096 D88 is exact: retired handles return reason-free public 410, release is blocked absent a distinct audited Feature 011 staff capability, reserved release is unauthorized, and reissue inherits no identity/history/feedback/rank/sales.
  - **Half closed, with the half that is closed named exactly.**

    **Built and proved — the reason-free public 410.** the `handle_retirement`
    migration records the generation; `ever_now_auth::handle_retirement` is the single read
    both callers use; `GET /v1/handles/{h}` answers the third state `retired` with a date and
    nothing else; `POST /v1/handles/claim` answers **410 `handle_gone`**; and `/{handle}` renders
    410 with `noindex` and no canonical. Reason and prior owner are not on
    `ever_now_auth::HandleRetirement` at all rather than filtered per caller.

    Evidence, each with the control that makes it evidence:
    `crates/api/tests/handle_state.rs` — the fixture is retired **with** a reason and a prior owner,
    so their absence from the response is a projection decision and not an empty column; a raw
    `UPDATE account SET handle` is refused by the trigger while the same statement with an unretired
    name succeeds; `UPDATE`/`DELETE` on a retirement are both refused and the row is then still
    read back. `apps/web/e2e/retired-handle.spec.ts` — 410 with no private string and neither claim
    door linked, the claim refused **and the `account` row asserted unmoved**, and a CONTROL test
    holding the other two states (available still 404s and sells, held still 200s).

    **Deliberately NOT built, per the plan's own words** (*"Apply D88 without creating a release
    surface"*): there is no `released_at` column, no release route and no staff action. The
    capability `identity.handle.release_retired@1` stays declared in `crates/auth/src/scopes.rs`
    and reachable by nothing.

    **Still open:** the Feature 011 audited staff capability itself, the reserved-release branch,
    the reissue generation with no imported history, and
    `contracts/handle-retirement-policy.schema.json` with its invented-release fixture. This item
    stays unticked until those exist — the 410 is one clause of four.
- [ ] CHK097 D87 and D109 are exact: appeal/refusal evidence accepts only normalized links and bounded free text, plus server-issued Feature 027 upload ids as the one file reference later seller appeal evidence may carry once Feature 027 is approved; every file/blob/object/data/base64/multipart upload or smuggling shape fails before persistence or effects, with reciprocal v2 drift proof.

## Requirements-to-Tasks Trace

| Requirement/outcome | Primary tasks |
|---|---|
| FR-001 | T098, T105 |
| FR-002 | T004, T021, T025, T029, T035, T098 |
| FR-003 | T014, T029, T037 |
| FR-004 | T028, T031, T039 |
| FR-005 | T011, T012, T031, T040 |
| FR-006 | T013, T033 |
| FR-007 | T006, T026, T027, T034 |
| FR-008 | T015, T032 |
| FR-009 | T016, T029, T030, T032, T036–T038 |
| FR-010 | T006, T015, T022–T024, T027, T031, T035 |
| FR-011 | T015, T017–T020, T024, T031, T093, T096 |
| FR-012 | T033, T041, T049, T105 |
| FR-013 | T042 |
| FR-014 | T002, T005, T019, T041, T042, T044, T049, T050, T057–T060, T093, T098, T104, T106. **D105 hold**: FR-014 is neither built nor accepted until it is decided how accounts are created, which is **OPEN**; see the D105 note beside `spec.md` FR-014. Every task in this row except T002 and T005, which only record rulings, carries a D105 note naming its FR-014 parts. So do T018, T048, T055, T075, T078, T087, T090, T091, T102, T105, T109 and T112, which build or prove FR-014 behaviour without being traced to it here. |
| FR-015 | T041, T049, T056, T105 |
| FR-016 | T044, T052 |
| FR-017 | T044, T051, T056, T059 |
| FR-018 | T043, T051 |
| FR-019 | T042, T043, T058, T060, T065, T070 |
| FR-020 | T048, T060 |
| FR-021 | T013, T049, T065, T070 |
| FR-022 | T005, T033, T044, T049, T052, T102 |
| FR-023 | T001, T018, T019, T021, T041, T050, T093 |
| FR-024 | T063, T068 |
| FR-025 | T007, T019, T021, T061, T062, T066, T067 |
| FR-026 | T065, T070 |
| FR-027 | T043, T070, T098 |
| FR-028 | T080, T085 |
| FR-029 | T005, T019, T041, T049, T060, T065, T070, T074, T075, T078, T086, T093, T098, T104, T106 |
| FR-030 | T074, T075 |
| FR-031 | T074, T075, T078 |
| FR-032 | T071–T073, T080 |
| FR-033 | T075 |
| FR-034 | T074, T075 |
| FR-035 | T003, T076, T079, T086 |
| FR-036 | T077, T081 |
| FR-037 | T044, T056, T057, T059, T083, T088, T089, T094, T105 |
| FR-038 | T005, T018, T019, T090, T092, T093, T106 |
| FR-039 | T089, T094, T095 |
| FR-040 | T098–T102 |
| FR-041 | T019, T021, T087, T091, T093, T104, T105 |
| FR-042 | T019, T021, T087, T091, T102, T106 |
| FR-043 | T005, T019, T021, T039, T087, T088, T091–T093, T102, T104–T106 |
| FR-044 | T077, T081, T106 |
| FR-045 | T026, T044, T047, T052 |
| FR-046 | T029, T046, T054 |
| FR-047 | T045, T047, T053, T057, T059 |
| FR-048 | T011, T012, T018, T021, T104 |
| FR-049 | T010, T029, T078, T098 |
| FR-050 | T007, T064, T068, T069 |
| FR-051 | T009, T108 |
| FR-052 | T078, T098, T110 |
| FR-053 | T060, T075, T106, T109 |
| FR-054 | T059, T111 |
| FR-055 | T101, T105, T106, T112 |
| FR-056 | T104–T106, T113 |
| FR-057 | T010, T098, T102, T114 |
| FR-058 | T007, T098, T115 |
| FR-059 | T075, T098, T116 |
| SC-001 | T011, T012, T040 |
| SC-002 | T013, T033, T049, T065 |
| SC-003 | T014, T029, T037 |
| SC-004 | T017, T031, T096, T097 |
| SC-005 | T041–T044, T049, T051, T055, T057–T060 |
| SC-006 | T071–T086, T105, T106 |
| SC-007 | T039, T056, T057, T059, T083, T088, T089, T092–T094, T105, T106 |
| SC-008 | T003, T021, T076, T079, T086 |
| SC-009 | T044–T056, T057–T060 |
| SC-010 | T008–T010, T098–T107 |
| SC-011 | T009, T108 |
| SC-012 | T078, T098, T110 |
| SC-013 | T060, T075, T106, T109 |
| SC-014 | T059, T111 |
| SC-015 | T101, T105, T106, T112 |
| SC-016 | T104–T106, T113 |
| SC-017 | T010, T098, T102, T114 |
| SC-018 | T007, T098, T115 |
| SC-019 | T075, T098, T116 |
| GATE-001..007, D87, D88 | T001–T008, T115, T116 plus the dependent rows above |

## Notes

- Remaining unresolved decisions and unresolved portions of partially ruled decisions block
  activation as recorded in the table above; GATE-001 is ruled for target account birth and GATE-003
  is ruled for future target signed-out initiation, while their stated legacy/disposition dependencies remain open.
  - **Note (D105)**: "GATE-001 is ruled for target account birth" holds only as far as the ruling's words go (an account is created after payment). Whether a sign-in link may create an account is **OPEN**; see the D105 note under the Decision Status table.
- `/speckit-implement` must not modify checklist markers.
- Review requirements quality independently from code completion and approval status.

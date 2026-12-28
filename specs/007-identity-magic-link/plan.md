# Implementation Plan: Identity, Magic-Link Login, Sessions, and Launch Auth

**Spec**: [spec.md](spec.md)

**Input**: Corrected Feature 007 specification plus a review of the existing implementation. This is
a correction plan: some code exists, but no task is complete merely because a
similarly named implementation or test exists.

## Summary

Retain the Rust-native magic-link/session design selected by D12 while repairing its public abuse
boundary and launch evidence. Replace the non-atomic historical `COUNT` admission with bounded
Postgres-time scope/event state under one DB-owned policy head; return a neutral structured retry
contract; make credential parsing and link confirmation unambiguous/scanner-safe; linearize session
authorization with protected writes; freeze compatibility guest writes before the exposure audit;
add retention/metrics; and run the complete browser suite in separate compatibility and launch-auth
jobs with release binaries, explicit actors, non-mutation controls, `forbidOnly`, and labelled artifacts.

Rulings GATE-001..007 on link verification mode, legacy account/guest disposition, alias
handling, TTL/retention, quotas/source trust, and handle allocation/grammar remain plan gates. The
payment-creates-the-account ruling already fixes new account birth as successful-payment-only and replaces future unowned
guest money effects with a neutral e-mail-bound login/payment continuation. Work
that depends on one of them cannot be implemented by assumption.

- **Note (D105)**: "already fixes new account birth as successful-payment-only" is SPEC's
  reading of the payment-creates-the-account ruling, not the ruling's words, which say an
  account is created after payment and do not say a sign-in link may not create one (D105 binding
  constraint 1). Whether a sign-in link may create an account is **OPEN**, so it is
  one more plan gate, and D105 holds all of FR-014 until it is decided; see the D105 note beside
  `spec.md` FR-014.

## Technical Context

**Language/Version**: Rust 1.98 edition 2024; TypeScript 5.9; Node 24
**Primary Dependencies**: axum, tokio, sqlx/Postgres, time, rand, sha2; exactly pinned Rust `hpke`
0.14.0 with `default-features = false` and only `alloc,getrandom,x25519,chacha` (MIT/Apache-2.0;
no `danger` API or custom HPKE); SolidStart/SolidJS; Node Web Crypto; Playwright; existing
transactional outbox plus `ever-now-notifier-api` and `ever-now-plugin-notifications-novu`; hosted Novu
using its active primary Resend integration per D13; CI-only private synthetic mail-provider harness
**Storage**: PostgreSQL 17 with distinct bootstrap/migrator/issuer/delivery LOGIN roles plus a
credential-free NOLOGIN object owner; private host-mounted local
maildrop plus persistent role-projected 0700/0600 crypto and random Postgres bootstrap/migration/
issuer/delivery credential bundle for the built-in one-command self-host notifier; Postgres internal-
network-only by default; no Valkey or new required service
**Testing**: Rust unit/integration tests against real Postgres; axum assembled-router tests;
Playwright Chromium; query-plan/scale controls; repository preflight
**Target Platform**: Linux container/service and modern browsers; official one-command self-host is
Linux or WSL2 with Linux-filesystem-backed secret/maildrop roots. Native Windows is a supported client/
test runner but its Docker bind mounts do not qualify as POSIX owner/mode/no-follow proof
**Project Type**: Rust web service + SolidStart web application in the existing monorepo
**Performance Goals**: Bounded current-window admission with no historical-token scan; 32-way
concurrency exactness; one-million-expired-row plan evidence; candidate public-login throughput,
latency, lock-wait, timeout, and error budgets committed in a reviewed evidence manifest before the
qualifying run. Measurement may justify a later budget revision, but that revision requires a fresh run
**Constraints**: No raw credentials/PII in Ever Now-controlled telemetry/evidence; external Novu/Resend
copies are GATE-005-classified and never imported into evidence; DB time is authoritative; neutral account
existence; app+Postgres-only compose with private local maildrop; one transaction for
admission+token+mail; no implicit guest demotion;
permissive licenses only
**Scale/Scope**: Public anonymous login endpoint, multiple API replicas, 100k+ accounts and at least
one million expired auth/admission rows; two complete browser postures against independently reviewed,
versioned expected-ID plus per-test actor/posture manifests generated from the exact candidate.
Executable instance cardinality comes only from the reviewed manifest after parameterized expansion, never a hardcoded source count.
Every qualifying performance and E2E run loads the same versioned deterministic power-law corpus with
at least 100,000 profiles, 100,000 rank claims, 100,000 tags, and 100,000 bids; evidence records the
seed/version/digest/counts/distribution and proves auth actor fixtures do not alter corpus semantics.

## Constitution Check

*GATE: Re-check after design and before implementation.*

| Principle | Plan evidence | Result |
|---|---|---|
| I — plugin architecture | Identity stays core; mail crosses the provider-neutral `Notifier` port; only the composition root binds the D13 Novu/Resend plugin and auth imports no provider | PASS |
| II — permissive licenses | Rust HPKE is pinned to maintained `hpke` 0.14.0, MIT/Apache-2.0, minimal fixed-suite features; lockfile/license/advisory/KAT review and `cargo deny` are mandatory; no custom HPKE | PASS |
| III — privileged money path | Auth resolves identity only; money handlers keep their transaction/idempotency rules; signed-out acquisition permits only the neutral downstream-gated intent plus notification-mail continuation and proves no payment-provider checkout/charge, domain, or ledger effect | PASS |
| IV — realtime not dependency | Auth uses ordinary HTTPS; no login or money action rides SSE/WS | PASS |
| V — measured performance | One-million auth rows plus the same deterministic 100k+ each profile/rank-claim/tag/bid power-law corpus in every qualifying performance and E2E posture; predeclared budgets and exact concurrent tests replace intention | PASS |
| VI — spec first/approved | GATE-001..007 are explicit gates; dependent tasks remain blocked | PASS |
| VII — spec + docs + tests | Contract, Postgres races, dual-posture Playwright, non-mutation controls, docs, and metrics are tasks | PASS |
| VIII — self-hostable | `docker compose up` remains app+Postgres; persistent crypto+random DB credential bootstrap, one-shot least-privilege role setup, internal Postgres, and built-in 0700/0600 host-only maildrop make login-link issuance/retrieval usable without default credentials/stdout/public routes and refuse unsafe public posture. A fresh unknown mailbox still cannot create an account/session until Features 009/010/012 provide the ruled paid/legal onboarding path | PASS |
| IX — one domain/action layer | Magic link lands on web origin; API remains the one action layer | PASS |
| IX-bis — no walled garden | Public profile/board/link reads stay open; owned writes require a live principal or begin Feature 007's bounded frozen-intent continuation through its typed port | PASS |
| X — honest artifacts | Existing code is labelled partial; checkboxes require fresh final-SHA evidence | PASS |

- **Note (D105)**: row VIII's "A fresh unknown mailbox still cannot create an account/session
  until Features 009/010/012 provide the ruled paid/legal onboarding path" states the reading D105 binding
  constraint 1 flags. Whether a sign-in link may create an account is **OPEN**; see the
  D105 note beside `spec.md` FR-014. A first sign-in creates the account, and D105's "a free sign-in link
  is enough" rests on that.

## Current-State Evidence and Gaps

| Area | Confirmed current behavior | Gap this plan owns |
|---|---|---|
| Token/mail atomicity | `issue_login` writes hashed token and mail in one transaction | Admission before it is non-atomic |
| Address limit | The current code uses a per-address PostgreSQL advisory transaction lock and its 32-way race admits exactly five; API has login 429 | Multi-scope address/source/provider policy, stable cross-scope locks, DB-owned version/rotation, bounded history, and acquisition-route 429 parity remain |
| Query shape | `COUNT(login_token)` over address/time | No bounded bucket/index/retention; public work grows forever |
| Layering | Per-address only | Trusted-source and provider/global protection absent |
| Verification/session | Single-use consuming update, hash-at-rest, revoke, browser cookie E2E | GET consumes immediately; URL/account-switch/session-write linearization and DB-time need proof |
| Handle | One-per-account and uniqueness constraints/test coverage | Account/handle eligibility depends on GATE-001/007 |
| Launch flag | Rust tests manually exercise both `AppState` values | CI boots only default-off; 42/32 local flag run fails in anonymous fixtures |
| Browser evidence | The current suite has 26 spec files/96 static declarations and CI executes a suite using debug binaries | No independent reviewed ID+actor manifest/digest or executed-result validation, so manifest+report can shrink/listed-only/skip false-pass; no required-auth job, release-binary boot, or qualifying posture artifact |
| Guest cutover | No production Ever Now deployment today | No transactional guest-write freeze; a pre-rollout exposure audit can become stale |
| Production mail | Login writes a plaintext link into `mail_outbox`; notifier/Novu crates are empty stubs; dev mailbox can read it | No HPKE/key lifecycle, `Notifier` implementation, D13 Novu/Resend workflow/integration, sender lease/journal/idempotency/reconciliation, external-processor retention, private launch-E2E sink; web proxy can expose dev route |
| Browser security | HttpOnly/Lax/path cookie and safe `next` exist; check-mail redirect puts full e-mail in `?to=` | No adversarial continuation contract, PII-free check route, deployed-HTTPS/trusted-proxy, CSRF/origin, private no-store, or approved-origin proof |
| Handle allocation | Direct free one-time claim and three runtime reserved/grammar copies (Rust, Solid source, production `serve.mjs`) | Product describes payment/soft hold; grammar/reserved copies conflict and drift; root static routes are not mechanically reserved |

## Phase 0 — Research Decisions

See [research.md](research.md). The technical plan adopts:

1. Persisted, bounded `login_admission_scope`/`login_admission_event` state under one DB-owned active
   policy/digest head, using one post-lock PostgreSQL `clock_timestamp()` sample, deterministic lock
   order, one conservative old/new transition at a time, an immutable-id/monotonic-generation
   active-plus-previous admission-key projection, and an initial no-issuance legacy drain. Advisory-lock plus historical count
   was rejected as unbounded; in-memory limits were rejected as replica-local.
2. One transaction for all admission scopes, token, and mail. Any refusal/failure rolls back every
   write.
3. Structured neutral 429 with the maximum applicable DB-derived `retry_at` and integer `Retry-After`.
4. Separate CI jobs/databases/processes for compatibility and launch posture; release binaries in
   the launch lane; explicit actor fixtures; executed JSON results must exactly match reviewed,
   versioned per-posture ID plus per-test actor baselines with one terminal pass per expected instance and zero skips/
   empty results/root errors; machine-readable results are scanned before approved
   `always()` upload, with only a credential-free summary uploaded on contamination/failure.
5. Non-mutating token GET → exact versioned Node Web Crypto AES-256-GCM HttpOnly intent with
   origin-posture/path/purpose/expiry/nonce AAD and retained decrypt-only keys → web-server
   `POST /v1/auth/inspect` for the private/no-store target mailbox → clean explicit POST confirmation;
   different-account switch refusal; session validation and protected writes share a DB transaction.
   Inspect, binding-grant, and continuation status/resume run only on the public-router-absent internal
   application listener and require the exact rotating `ever-now-private-web-caller-v1` file-projected
   capability before body parsing; that transport capability never substitutes for a mailbox bearer.
6. A transactional guest-write gate closes before the full route-inventory exposure audit.
7. Credential mail is HPKE-sealed and drained through the provider-neutral `Notifier` port and the
   D13 `notifications-novu` REST adapter into exact email-only `auth-magic-link-v1` on hosted Novu's
   active primary Resend integration with click/open tracking disabled, no external assets/outbound
   webhook, and signed non-engagement inbound status only; a stable logical `transactionId` and separate
   HTTP-attempt `Idempotency-Key` plus retained `novu-trigger-json-v1` exact-byte digest reconcile
   ambiguity, while definitive cached errors terminate that credential. Concurrency-safe persistent
   atomic-no-replace local secret bootstrap plus a no-clobber built-in private maildrop preserve
   app+Postgres one-command composition.
   A DB-owned writer cutover
   blocks legacy plaintext producers, legacy rows are encrypt-or-terminally-suppress migrated, and
   unknowable delivery enters `delivery_unknown`, never blind retry.
8. Bounded batch cleanup plus non-PII metrics. No new production cache/service.

## Phase 1 — Design

### Data

[data-model.md](data-model.md) defines Account, LoginToken, LoginAdmissionPolicy/Scope/Event, Session,
MailOutboxLogin, CredentialPayloadPolicy, WebVerificationIntent, AuthPosture, RetentionCursor,
GuestWriteGate, and GuestMoneyExposure. The migration sequence is additive: create policy/scope/
event/gate/cleanup/credential structures and indexes before switching writers. Never use a
destructive default or infer historical account, payment, handle, or guest-money ownership.

### API

[contracts/openapi.yaml](contracts/openapi.yaml) defines the identity endpoints, including the
web-server-consumed non-mutating token inspection operation, exact success, neutral verification
failure, 400/401/403/409/422/429/503 shapes, and a normative default-deny money-route authorization
overlay that must match router inventory and API docs bidirectionally. The package contract is
normative for this feature even though the repository does not yet publish a global OpenAPI file.

### Runtime flow

```text
request
  -> in same-browser mode, prior no-JS 303 obtains/echoes a fixed DB-time authenticated binding grant;
     only the private non-mutating grant API runs and no persistent row/token/mail is written
  -> validate ever-now-email-v1 + exact normalization
  -> resolve trusted source (configured proxies only)
  -> BEGIN; lock active policy and every deduplicated provider/source/address scope/key in stable order
  -> sample exactly one post-lock DB clock_timestamp()
  -> inspect all scopes at that instant; refuse with maximum DB-derived retry instant OR
     insert scope events + issuance-bound token hash + credential-classified mail outbox at that instant
  -> COMMIT
  -> neutral success / neutral structured retry

mail delivery
  -> claim bounded lease + commit attempt/idempotency journal
  -> recompute recipient HMAC from canonical to_email; constant-time compare or quarantine
  -> decrypt HPKE credential only in delivery role; reconstruct exact versioned body and digest-check
  -> BEGIN final guard; same-browser locks binding -> token hashes -> outbox ids -> attempt ids;
     cross-device delivery omits binding and starts at token. Verification and continuation settle/cancel/
     expiry/cleanup instead start at canonical mailbox; same-browser continuation transitions snapshot all
     link-persisted binding hashes before acquiring bindings, then token/outbox/attempt sets, mailbox, and
     linked action-intent ids
  -> re-read lease/terminal/supersession state; sample post-wait DB clock_timestamp(); require remaining
     life > provider deadline + useful post-accept lifetime; require locked invocation n<count and exact
     due backoff[n-1], then increment to n+1, clear due fields, and commit exact-attempt provider_started
  -> only then invoke Notifier -> notifications-novu REST; email-only auth-magic-link-v1 -> primary Resend
     with stable transactionId + journaled Idempotency-Key/versioned deterministic body
  -> local maildrop instead prepares/fsyncs the exact temp first, runs the same final guard/commit, then
     atomically no-replace publishes; slow fsync expiry removes only the known temp and sends nothing
  -> after outcome k<count schedule only exact DB-outcome-time + backoff[k-1]; k=count reads no array
     element and starts no further call; every call/replay consumes a never-refunded committed slot
  -> persist/adopt Novu transaction + message receipt OR definite retry OR automatically reconcile/
     quarantine delivery_unknown until authoritative provider evidence or DB expiry; no manual resolution

token GET / prefetch
  -> no consume/session/account mutation
  -> parse raw posture cookies before library normalization; reject duplicate/folded ambiguity
  -> server-side non-mutating inspect obtains DB expiry/target
  -> compute bounded expiry from DB instants + measured round trip
  -> seal exact-header encrypted HttpOnly intent; no-store/no-referrer; redirect to clean URL

clean confirmation render
  -> parse authenticated header, reject expired/wrong-mode, then unseal intent
  -> web server POSTs token in JSON body to /v1/auth/inspect again
  -> API returns private/no-store target mailbox or neutral invalid-link response; no mutation

explicit same-origin confirmation POST
  -> unseal server-side; check current session/account-switch rule
  -> same-browser: binding -> sibling token hashes -> outbox ids -> attempt ids -> mailbox bytes -> action-intent ids -> continuation token-link hashes -> session hashes -> account ULIDs -> domain keys
  -> cross-device: mailbox bytes -> target token -> target outbox -> attempt -> action-intent -> continuation token-link -> session -> account -> domain
  -> protected actions use the shared session -> account -> domain suffix
  -> sort every set by its specified raw encoding; mixed-mode writers fail readiness
  -> after the final lock sample/reuse one DB clock_timestamp()
  -> one atomic token consume at that post-lock instant
  -> existing eligible account: mint session hash; same-account flow revokes/replaces old session
  -> pure-login unknown mailbox: consume only that token; private account_required; zero continuation/
     action/provider/domain/ledger effect
     [D105 note: this branch is the reading D105 binding constraint 1 flags. Whether a
      sign-in link may create an account is OPEN; not built until it is decided; see spec.md's note beside FR-014]
  -> acquisition-linked unknown mailbox: the pre-provider transaction already created one Feature-007-
     owned paid-signup continuation plus exactly one immutable clipped-expiry action intent; cancel/expiry affects only unexecuted and external-started/unapplied
     work keeps the continuation nonterminal until authoritative reconcile plus apply/compensate; no
     account/session/new notification-provider/payment-provider/domain/ledger effect
     [D105 note: "no account/session" for this branch is the same reading. Whether a sign-in
      link may create an account is OPEN (same open question); D105 constraint 1 holds all of FR-014,
      so not built until it is decided; see spec.md's note beside FR-014]
  -> when the token link names an action intent, snapshot token/continuation/action-intent/binding expiries,
     signed policy id/generation/digest + resume TTL, and exact GATE-005-clipped resume-authority expiry
  -> API returns that DB expiry only in the conditional canonical server handoff header; web strips it,
     keeps the exact 202 JSON, and replaces verify intent with purpose/path-separated HttpOnly continuation
     envelope carrying the same token plus conservative Max-Age; pure login has no link and issues none
  -> one-time raw response to web origin
  -> HttpOnly cookie; server-to-server forwarding

clean GET /login/continue or exact empty-form same-origin POST /login/continue
  -> open only the purpose-separated continuation envelope; private-call status or resume with token plus
     mode-required binding, never browser ids/e-mail/account/provider input
  -> same-browser binding -> source token -> mailbox -> mapped action-intent -> token-link; cross-device
     mailbox -> source token -> mapped action-intent -> token-link; re-read DB time/mapping after waits
  -> status is non-mutating; resume remains unavailable until Feature 010 publishes the private typed
     `F010-IDENTITY-CONTINUATION-PORT-v1` with the exact Feature 011 signature; current session/actor-scoped
     T075 is forbidden for this path
  -> return only continue_payment/processing/completed/unavailable; unavailable cases are one neutral
     private/no-store oracle and clear cookie; never mint account/session or expose intent/provider ids

protected money mutation
  -> BEGIN; resolve/lock live session and applicable gate/domain rows, then sample one DB clock_timestamp()
  -> apply route-policy/default-deny authorization + domain/ledger/outbox write
  -> v2 buyer refusal/seller appeal require the matching persisted current-session actor; body actor, login
     token, verification intent, and continuation authority are never principals and signed-out is 401/no write
  -> staff decision requires the distinct audited capability and has no direct money; legacy resolve is 410
  -> COMMIT (or revoke/expiry wins and nothing writes)
```

### Canonical and reciprocal contract reconciliation

- Root `specs/007-identity-magic-link/` is authoritative. The legacy `.specify/specs/...` directory remains
  additive and generated from canonical bytes, with only the declared repository-link depth projection.
  `tools/validate-package.mjs` compares the complete relative file set and projected bytes, computes the
  canonical path-sorted fingerprint, discovers only root `specs/*/spec.md`, and proves an omitted
  Feature 007 discovery entry fails even when the mirror exists.
- Keep `x-money-route-policy` v1 as immutable compatibility evidence. Publish
  `identity-write-route-inventory-v2-slot-refuse-v1` separately with exact refusal 202, seller appeal 202,
  staff decision 200/non-money, and legacy resolve 410/zero-write semantics. One generated route inventory,
  assembled router and docs generation selects one version; mixed generations fail before registration.
- Pin the future Feature 010 private interface to `F010-IDENTITY-CONTINUATION-PORT-v1`, exact operations
  `getIdentityBoundActionStatus`/`resumeIdentityBoundAction`, Feature007-private caller, the three-field input,
  Feature-010-derived downstream tuple/key, and four coarse statuses. Current T075 remains a red fixture.
- Append the typed account-created source event in the same qualifying-capture application transaction.
  Feature 011's inbox consumes its stable id exactly once; post-commit direct writes are forbidden.
- Split public `contracts/openapi.yaml` from internal `contracts/openapi-internal.yaml`; public client/docs
  generation reads only the former and fails on any private-path intersection.
- Route T104-T106 output through Feature 008's exact bundle layout, canonical schemas and exact-success
  aggregate. `apps/web/e2e/expected-ids.launch.json` contains six distinct signed-out post-capture lifecycle
  instances, and wrong-SHA/schema/result plus omission mutations remain permanently red.
- Apply D88 without creating a release surface: public retired handle read/claim is reason-free 410; retired
  release waits for a distinct audited Feature 011 staff action, reserved release stays unauthorized, and any
  later reissue has a fresh identity generation with no imported history/feedback/rank/sales.
- Apply D87 and D109 to the v2 refusal and appeal seams: creation has no evidence and buyer refusal stays
  evidence-free; later seller-appeal references are typed normalized links, bounded free text, or (once Feature
  027 is approved) server-issued Feature 027 upload ids; every byte-smuggling shape fails before effects.

### Rolling compatibility

0. Before any non-synthetic migration/cutover, require the real `ever-now-migrate --evidence` runner to
   validate a fresh RFC-8785 canonical owner-Ed25519-signed secret-free manifest bound to exact DB
   system-id/OID/name, migration-chain digest, backup/rehearsal/inventory/no-egress/media/owner/rollback/
   purge evidence before its global lock or first mutation; then verify a recent restorable backup at its destination;
   record restore point/id+timestamp, restore rehearsal/evidence, dry-run inventory, named owner, and
   rollback/forward-recovery procedure. Classify pre-redaction media as credential-bearing: encrypt in
   transit/at rest, restrict access/log/artifact projection, approve retention/purge and destruction under
   GATE-005, and rehearse only sender-disabled/no-egress with a secret-canary scanner self-test and
   redacted output. Stop if any evidence is missing/stale. Disposable isolated CI
   databases have no separate attestation/bypass and use the same globally locked catalog-empty fresh-
   provenance marker as a provenance-proven never-initialized official install. That exemption ends on
   marker consumption or any user/domain/credential state. No step
   below authorizes a real deployment or data change.

1. Add legacy-mode admission policy/scope/event/DB guard, guest-gate, RFC-9180 credential-payload
   policy/fields/enforcement, durable account proof, indexes, inventories,
   and retention in forward-compatible migrations. Existing accounts/handles become explicit
   `legacy_unruled`; no payment/login/handle qualification is inferred.
2. Provision/test bootstrap/migrator/issuer/mail-delivery LOGIN roles plus the credential-free NOLOGIN
   object owner, exact touched-public-object ownership, active/previous admission-key projection, and
   public/private credential-key ownership;
   deploy compatibility code that honors legacy admission until activation, writes only RFC-9180
   credential mail, refuses to deliver legacy plaintext, and transactionally checks the guest gate;
   require separate admission/credential/guest-gate capability evidence from every relevant writer.
3. Prove every admission writer capable, lock the head and enter DB-owned `draining`; both old and new
   issuance fail neutral for the longest legacy/new window by DB time and a paused legacy insert fails
   the guard. Only then atomically enter `active`/record the epoch and begin exact-cap claims.
4. Transactionally advance the DB credential-payload policy to `hpke_required`, so any old plaintext
   login writer fails closed. Inventory legacy login-template rows; HPKE-seal and replace only still-live,
   exactly structurally valid rows under the restricted migration role and terminally suppress/expire/
   redact every other row. Prove zero plaintext credential rows before key/delivery cutover.
5. Audit legacy e-mail parser/collision, account-proof, and handle-allocation states; apply only the
   GATE-001/004/007 approved dispositions and retain neutral public responses.
6. Run both named browser lanes on the exact release candidate.
7. Transactionally close/increment the legacy guest-write epoch and drain/classify in-flight effects. A
   racing legacy guest write must either commit before the epoch or be refused; target signed-out requests
   create only the neutral Features-009/010/012 e-mail-bound continuation, never an unowned domain effect.
8. Audit the now-stable guest-money state and satisfy GATE-003; record epoch/SHA/snapshot evidence.
9. Roll fresh launch-posture processes, prove no old writer remains, and keep guest gate closed.
10. Verify diagnostics report launch posture and browser/auth smoke tests pass. A preactivation
    rollback keeps additive schema in place but inactive. Once plaintext is sealed/redacted/suppressed,
    in-place reversal is impossible; restore the recorded backup to a sender-disabled/no-egress isolated
    database, reconcile and secret-scan forward, repeat the audited cutover, then purge on schedule. A rollback keeps the
   gate closed unless compatibility guest writes are explicitly re-authorized. This plan does not
   itself authorize a deployment.

## Project Structure

### Documentation (this feature)

```text
specs/007-identity-magic-link/             # authoritative discovery package
├── .canonical-package
├── spec.md
├── plan.md
├── research.md
├── data-model.md
├── quickstart.md
├── contracts/
│   ├── openapi.yaml
│   ├── openapi-internal.yaml
│   ├── identity-continuation-port.schema.json
│   ├── identity-write-route-inventory.schema.json
│   ├── account-created-source-event.schema.json
│   ├── feature008-evidence-composition.schema.json
│   ├── feature008-evidence-mutations.schema.json
│   ├── handle-retirement-policy.schema.json
│   ├── examples/
│   ├── migration-evidence.schema.json
│   ├── migration-evidence-signature.schema.json
│   ├── migration-destruction-proof.schema.json
│   ├── migration-owner-trust.schema.json
│   ├── provider-deletion-proof.schema.json
│   └── retention-policy.schema.json
├── checklists/
│   └── requirements.md
├── tools/
│   └── validate-package.mjs
└── tasks.md

.specify/specs/007-identity-magic-link/     # retained byte-identical compatibility mirror
```

### Source Code (existing monorepo)

```text
crates/
├── auth/
│   ├── src/lib.rs
│   └── tests/identity.rs
├── api/
│   ├── src/{auth,lib,market,claims,slots,my,profiles,wallet}.rs
│   └── tests/{http,require_auth}.rs
├── db/
│   └── migrations/
├── contracts/notifier/
├── plugins/notifications-novu/
├── plugins/notifications-maildrop/
└── worker/
    └── src/lib.rs
apps/web/
├── src/routes/login/{index,check,verify}.tsx
├── src/server/session.ts
├── e2e/{global-setup,helpers,login,authed-bid,...}.ts
└── playwright.config.ts
.github/workflows/ci.yml
docs/architecture/{testing-and-verification,devops-and-deploy}.md
docs/product/{personas-and-flows,pages-and-ia}.md
```

**Structure Decision**: Extend the existing core auth/API/database/web paths and the already-scaffolded
provider-neutral notifier contract/Novu plugin; add one small built-in maildrop adapter inside the app
composition rather than another service. Do not introduce an auth microservice, Node auth server,
Redis rate limiter, direct Resend client, or provider dependency inside auth.

## Verification Strategy

0. The executable pre-lock migration-evidence guard proves exact signed DB/chain binding plus verified encrypted/restorable credential-bearing backup,
   restore point/rehearsal/dry-run inventory/owner, least-privilege/no-egress sender-disabled restore,
   canary scanner, GATE-005 purge/destruction, and forward-recovery plan; missing/stale evidence refuses,
   except only the provenance-proven globally locked pristine empty-install migration session before any state exists.
1. Migration apply plus mixed-version writer/policy/digest-key compatibility tests, including the
   legacy drain and rejected `A -> B -> C` / `K1 -> K2 -> K3` admission bridge overwrite.
2. Preserve the current 32-way/two-pool exactly-five address-race control, then add red tests for the
   still-missing multi-scope lock/policy/version behavior; do not reuse the historical 10/64 defect as current.
3. Atomic scope/event tests for success, cross-scope rollback, lock order, post-lock DB time, maximum retry
   instant, expiry boundary, policy/key overlap, and cleanup.
4. Assembled-router contract tests for success/429 headers/body and neutral known/unknown behavior.
5. Prior request-cookie round trip, scanner-GET/explicit-POST, exact intent-envelope parser/tamper/
   audience/expiry and retained-key rotation, fixed binding/reuse-versus-newest lifecycle, token-URL
   leakage, pure-login unknown `account_required`/zero-continuation plus two acquisition tokens sharing one
   frozen-intent continuation and post-payment account login,
   account-switch, raw equal/different/folded credentials/cookies,
   session-revoke/expiry-versus-money-write, and handle concurrency tests.
   *Note (D105): the pure-login unknown `account_required` tests, and the two acquisition
   tokens that create no account before payment, in this item wait for the ruling on whether a
   sign-in link may create an account, which is **OPEN** (D105 binding constraint 1); see the D105 note beside `spec.md` FR-014, which
   holds all of FR-014 until then.*
6. Dual browser jobs with distinct databases and explicit actors, credential-free guest assertions,
   reviewed per-test actor/posture manifests, `forbidOnly`, no retries, release
   Rust binaries and production web artifact in launch posture, private provider sink, expected test
   independent versioned expected-ID+actor baseline/count, executed-result terminal-pass/root-error
   parser controls deriving `N` from the reviewed manifest and proving `N` pass/`N-1` fail/listed-only/
   skip/loop-ID and unchanged-ID guest→auth cases,
   local candidate evidence, exact secret-input canary true-positive/hash-false-positive scan, then approved-only
   `always()` upload or a credential-free failure summary.
7. One-million-row query plan/retention soak plus 1,000 distinct-address/source burst with provider
   circuit enabled and lock-wait/endpoint latency/throughput evidence.
8. Guest-gate close-versus-write barrier plus post-epoch exposure audit proof.
9. Credential-delivery crash/ambiguity/near-expiry controls in CI plus one secret-safe hosted-Novu/
   Resend staging delivery to an operator-controlled synthetic inbox, proving exact workflow/environment/
    integration/tracking/webhook posture, idempotency and transaction retention, logical transaction
    plus retained-version deterministic-byte exact attempt replay,
   actual-recipient HMAC,
   transaction/message receipt, normalized lifecycle status, SPF/DKIM/warm-up, and exactly one
   still-live arrival without fetching content for evidence.
10. Secret/PII scan of logs/artifacts/referrers/history/access logs plus full preflight on the exact final SHA.

## Complexity Tracking

No constitution violation is proposed. Persisted policy/scope/event/gate state adds bounded tables
and cleanup paths but avoids a new service and replaces unbounded/racy history work. Two CI jobs duplicate browser
runtime intentionally because process-global auth posture and database state must be isolated; a
single mutated process would not prove boot configuration.

## Approval Gates

- GATE-001 now fixes new-account creation to provider-confirmed settled payment only; it still blocks
  pre-feature `legacy_unruled` account/session/handle eligibility and remediation tasks.
  - **Note (D105)**: "only" is SPEC's reading, not the ruling's words, which say an account is
    created after payment and do not say a sign-in link may not create one
    (D105 binding constraint 1). Whether a sign-in link may create an account is **OPEN**
, and D105's "a free sign-in link is enough" depends on it; see the D105 note beside
    `spec.md` FR-014.
- GATE-002 blocks the final Feature-007 link-mode implementation/activation (same-browser or informed
  cross-device link) but not mode-neutral scanner/intent hardening. Numeric-code login is a separate spec.
- GATE-003 now forbids future unowned guest money effects and selects e-mail-bound login/payment
  continuation for signed-out initiation; it still blocks explicit pre-cutover guest-row/effect
  disposition and drain completion, not dual-posture CI.
- GATE-004 blocks alias folding and activation/migration of rejected or canonically colliding legacy
  addresses; trim+case validation and inventory work may proceed without rewriting/merging rows.
- GATE-005 blocks final link/request-binding epoch/useful minimum/cookie policy and grant-key horizon,
  web-intent TTL/key ring, identity-continuation action-intent TTL, continuation-resume capability TTL/
  envelope key horizon, external-result terminalization,
  session/admission/token/HPKE/recipient/outbox/attempt/local-maildrop plus
  credential-bearing backup-media maximum/destruction/evidence methods; and Novu/Resend region, typed
  runtime/audit roles, request deadline, invocation/backoff/reconciliation/derived horizon, every separate
  retention, per-object deletion anchor/maximum/mode/evidence, strict proof profile/verifier, and
  production activation—not configurable implementation/tests.
- GATE-006 blocks final quota/source constants, not atomic configurable admission.
- GATE-007 blocks final handle allocation/grammar behavior, not race/drift test scaffolding.

After those rulings, re-run the Constitution Check and update spec, model, contract, tasks, tests,
and user docs together before marking any dependent task complete.

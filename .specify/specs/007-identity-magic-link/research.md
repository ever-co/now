# Research: Identity/Auth Correction

**Evidence boundary**: the repository implementation and the rulings cited below. Every launch-relevant
fact must be copied into a repo-relative decision, spec, test, or evidence artifact.

## R1 — Identity stack and ownership

**Decision**: Keep auth inside the Rust/axum API and treat account/session resolution as core.
Auth issuance queues login mail through the existing transactional outbox and never invokes a
provider/plugin in its transaction. The existing mail-only worker later calls the D13-mandated
`ever-now-plugin-notifications-novu` adapter behind `ever-now-notifier-api::Notifier`; direct Resend and
provider vocabulary inside auth remain forbidden.

**Why**: D12 explicitly selects Rust-native in-house auth and rejects a Node auth service. Identity
is consumed by every action and capability boundary, while mail transport is owner-changeable.

**Rejected**:

- BetterAuth/Node sidecar: contradicts D12 and adds a required service.
- Auth as a product plugin: permits disabling the trust boundary and creates sibling-plugin edges.
- Direct SMTP/provider call in the login transaction: couples account entry to external I/O and
  makes token/mail atomicity ambiguous on timeouts.

## R2 — Atomic, bounded admission

**Decision**: Persist current-window `login_admission_scope` plus bounded event rows for address,
trusted source, and provider/global scopes. One database-owned active-policy head controls values,
writer capability, and digest-key overlap. In one transaction, use PostgreSQL time, acquire every
applicable scope/key in stable order, inspect all scopes, and only when none refuses insert scope
events, token hash, and mail.

Scope identity uses one fixed cross-version serializer, not an implementation choice: HMAC-SHA-256
over `ever-now-admission-scope-v1`, a zero byte, kind tag, u16be length, and canonical subject bytes.
Provider has an empty subject; address uses exact `ever-now-email-v1`; source is a family/prefix-tagged
masked binary network. The capability version and shared keyed vectors bind every rolling writer to
those exact bytes.

**Why**:

- A `SELECT COUNT(...)` then insert would race: concurrent same-address requests could all pass the
  count. `crates/auth/src/lib.rs` takes a per-address PostgreSQL advisory transaction lock and
  `crates/auth/tests/login_rate_limit_race.rs` proves a 32-way barrier admits exactly five. The remaining
  target work here is multi-scope address/source/provider policy, stable lock order, database-owned
  version/rotation, bounded history and exact retry evidence.
- Token-history counting grows forever and has no `(email, created_at)` index or retention.
- In-memory state is different on every API replica and disappears at restart.
- Bounded current-window state supports exact retry time, constant work, scale tests, and cleanup.
- A DB-owned policy head prevents mixed replica configuration or digest-key rotation from minting
  independent fresh budgets. It permits one transition at a time, retains the complete old/new policy
  and digest ids, and conservatively evaluates/records both until the longest window expires; a second
  transition is rejected instead of overwriting the bridge.
- Admission events remain bounded but are retained through a configured maximum transition horizon,
  so changing to a longer window cannot forget attempts already pruned under a shorter policy.
- Legacy source history cannot be reconstructed honestly. Activation therefore uses a DB-owned
  no-issuance drain for the longest legacy/new window before recording the exact-cap active epoch;
  availability is briefly reduced, but unmodeled recent traffic cannot become a fresh budget.

**Atomicity rule**: All scope consumption, token, and mail either commit together or roll back.
Scopes are ordered by exact `(scope_kind_tag, digest_key_id_ascii, scope_digest_raw32)` byte order,
where kind tags order provider/global before source before address, to avoid cross-request deadlocks. Every applicable scope is inspected before staging
events. The response uses the maximum retry instant of all refusing scopes from that same transaction.

**Rejected**:

- In-memory token bucket: replica-local and restart-bypassable.
- Postgres advisory lock + historical token count: can serialize an address but leaves unbounded
  scans, TTL cleanup ambiguity, and no durable operations view.
- Unique row per attempt plus `COUNT`: storage grows with attack volume and concurrency is still
  subtle unless a second lock exists.
- One global request quota: an attacker can consume it and lock out all users. A provider/global
  circuit is a protective ceiling/health guard layered after fair address/source budgets, not the
  sole admission rule.
- CAPTCHA: contradicts the agent-friendly/no-walled-garden direction and is not required to solve
  atomicity. Load is handled by bounded admission and provider protection.

## R3 — Database time

**Decision**: PostgreSQL time owns window start/end, retry instant, token/session creation, expiry,
and consume validity. Each correctness-critical transaction acquires the complete defined policy/
scope/token/account/session/gate lock set first, then samples exactly one PostgreSQL
`clock_timestamp()` scalar and reuses it for every decision and write. A pre-lock statement time or
`transaction_timestamp()` is forbidden because it can be stale after lock wait.

**Why**: The current handler supplies application time while row `created_at` defaults to database
time. An API replica 15 minutes ahead can count no recent rows while inserting rows stamped by the
database, bypassing the window indefinitely. Multiple replicas cannot share an app clock guarantee.

**Rejected**:

- NTP as correctness: useful operationally, not a transaction invariant.
- Injected app clock in production: good for pure unit tests, unsafe as the authority for persisted
  cross-replica admission.

## R4 — Neutral public retry contract

**Decision**: Preserve neutral success for plausible known/unknown addresses. When a caller exceeds
a budget, return HTTP 429 with one stable account-neutral error code, integer `Retry-After`, and a
DB-derived `retry_at`/seconds value. Refusal writes nothing.

**Why**: Plain text 429 tells a caller neither how long to wait nor a stable machine contract.
Classifying `TooMany` as permanently non-retryable encourages either immediate retry or silent
failure. Known/unknown parity prevents an account-existence oracle.

**Rejected**:

- Always 200 while silently dropping limited requests: hides retry timing from legitimate users
  and causes repeated submissions; it also makes provider failure indistinguishable from success.
- 422: means malformed input, so callers retry with edits rather than delay.
- Account-specific copy: creates an enumeration oracle.

## R5 — E-mail canonicalization

**Decision**: Define `ever-now-email-v1` as one deterministic ASCII grammar/canonical byte representation
shared by Rust, web, OpenAPI, and fixtures: trim outer ASCII space/tab; reject controls/non-ASCII;
unquoted dot-atom local part 1–64 bytes; ASCII DNS-label domain; canonical total at most 254 bytes;
lowercase local/domain. Reject quoted/comment/address-literal/Unicode/IDNA forms in this MVP. Do not
infer Gmail-style dot or plus aliasing until GATE-004 defines the provider policy.

**Why**: Generic OpenAPI `format: email` and divergent Rust/browser validators do not define the same
bytes, allowing rate-budget bypass. Provider-specific mailbox equivalence is not universal:
incorrect folding can merge distinct mailboxes, while no folding allows one inbox to consume several
budgets. The provider-alias tradeoff is a ruling; the base parser must nevertheless be exact.

## R6 — Token and session credential discipline

**Decision**: Retain OS-CSPRNG opaque 256-bit tokens, SHA-256 hash-at-rest, single-purpose login
tokens, atomic consume, revocable sessions, and HttpOnly web cookies. Inspect physical raw header
and Cookie fields before framework normalization; reject duplicate/equal/different/folded credentials,
both header shapes, and posture-cookie tossing before lookup, never demoting malformed/dead credentials
to guest. A token-bearing GET only seals a short-lived encrypted HttpOnly intent and redirects clean.
For an existing eligible account (including one created by settled payment), an explicit same-origin
POST consumes it and mints the session, so scanners cannot mint one. For an acquisition-linked unknown
mailbox, the POST instead returns private `continue_payment`, leaves the token live, and reuses only the
Feature-007-owned bounded payment continuation that the signed-out acquisition created before provider
I/O; settlement creates account/proof, after which ordinary explicit verification may consume. A pure-login
unknown mailbox instead consumes only its token and returns private `account_required` with no continuation.
A live different-account session blocks consumption/switching until explicit sign-out. Protected
session validation and money mutation share one DB transaction/lock boundary with revocation/expiry.
An expired/revoked optional browser cookie is cleared during this public credential-establishment
flow and does not block a separately valid link; that exception never applies to protected actions.
If GATE-002 chooses same-browser binding, a prior no-JavaScript 303/echo round trip calls one private
non-mutating API operation to mint a DB-time absolute-expiry HMAC-authenticated opaque grant containing
a fixed request-cookie nonce before token/mail issuance. Admission authenticates that grant and bounds
token expiry by its absolute expiry. Issuance never rotates/extends it: reuse-live-binding
supersedes sibling live tokens on first consume, while newest-request-wins supersedes them on admission;
both are bounded/indexed across addresses and isolate other browsers. Deployed HTTPS uses exact
`__Host-` session/request/intent cookies with `Secure; Path=/`; official loopback HTTP uses the
specified unprefixed scoped names.

**Note (D105)**: the pure-login sentence above (an unknown mailbox's token returns private
`account_required` with no continuation, so no account) is the reading D105 binding constraint 1 flags, and
so is the acquisition-linked sentence before it (the POST returns `continue_payment` and only settlement
creates the account). Whether a sign-in link may create an account is **OPEN**; see the
D105 note beside `spec.md` FR-014, which holds all of FR-014 until it is decided.

**Why**: These are already the strongest parts of the implementation and match D12/D63. Header
precedence can authenticate a principal an intermediary/caller did not intend; equal duplicates are
still ambiguous provenance. Immediate GET consumption lets mail scanners burn links or create a
scanner session. Blindly overwriting an existing cookie enables login CSRF/account switching.

**Rejected**:

- JWT browser sessions: harder immediate revocation and more data in a bearer credential, with no
  self-hosting benefit here.
- Raw token storage: database disclosure becomes account access.
- Cookie readable by JavaScript: expands any XSS into session theft.

## R7 — Account birth is payment-qualified

**Decision (payment-creates-the-account ruling)**: a person may initiate a money action while
signed out and supplies an e-mail at the payment step. If the canonical mailbox already belongs to an
account, no provider charge starts; the public response remains account-neutral and the mailbox receives
the login continuation. If it is new, only successful provider-confirmed settlement creates the account
and its payment proof, but settlement does not mint a browser session. The still-live token must pass the
ordinary explicit verification flow, whose single consume winner mints the session. Magic-link
verification alone never creates an unknown account.

**Note (D105)**: the ruling's words say an account is created
after payment. "Magic-link verification alone never creates an unknown account" above is SPEC's reading of
them, not ruling text, and so is the pure `/v1/auth/login` paragraph at the end of R7
(D105 binding constraint 1). So are "only successful provider-confirmed settlement creates the account",
the heading's "payment-qualified" and "The payment-as-account-birth ruling" below, wherever they are read
as payment being the only way an account is born. The account-birth half of GATE-001 is resolved only as
far as those words go, including where the next paragraph says "This resolves the account-birth half".
Whether a sign-in link may create an account is **OPEN**; see the
D105 note beside `spec.md` FR-014.

This resolves the account-birth half of GATE-001 and the future guest-write posture of GATE-003. It
does not rule legacy-account/handle evidence disposition. Feature 007 owns canonical mailbox, login,
session, `identity_continuation`, token links, and action-intent binding/transition functions. Features
009/010/012 use that state only through Feature 007's typed transactional port; Feature 010 owns the
payment operation/provider truth, Feature 012 owns legal consent, and neither may add a parallel
continuation writer. Feature 007 must not invent a second rail executor.

The cross-feature action intent is independently bounded by GATE-005 and clipped to the continuation
expiry at link time; a later login token cannot extend that intent. Feature 007 recognizes only
`unexecuted`, `provider_started_or_ambiguous`, `provider_terminal_unapplied`, `applied`, `cancelled`, and
`expired` classes. Cancel/expiry may change only `unexecuted` work. Once external execution may have started, the
mailbox continuation remains nonterminal until provider-authoritative reconciliation and idempotent
application or compensation, preventing both abandonment and duplicate external effects.

The payment-as-account-birth ruling removes any target-posture guest dispute lane. A post-purchase slot
dispute is an authenticated ownership action, not an acquisition action: only a live session whose account
matches the persisted slot buyer can authorize it. Body buyer, login token, verification intent, and the
mailbox continuation authority are deliberately insufficient and cannot freeze a slot. Current Feature 010
T075 is an authenticated actor/operator status/resume surface and cannot serve mailbox continuation.

The same mailbox must be able to view/resume that already-linked intent without an account/session or an
operator lookup surface. Reuse the still-live login token as the only mailbox bearer: snapshot its exact
action-intent link, token/continuation/action-intent/binding expiries, signed policy identity/TTL, and an
GATE-005-clipped resume-authority expiry in the database, then carry the token only inside a purpose/path-
separated HttpOnly AES-GCM continuation envelope. The verification action conditionally hands only that
canonical DB expiry to the server-side web caller, which strips the header, seals the token it already opened,
and preserves the exact status-only 202 body; a caller boolean or application-clock expiry is forbidden. Clean
`GET /login/continue` reads coarse status; exact same-origin empty-form `POST /login/continue` delegates
idempotent resume only after Feature 010 publishes `F010-IDENTITY-CONTINUATION-PORT-v1`: the exact private
interface receiving Feature 007's internally resolved frozen mapping and deterministic replay identity,
with no public operation id, token, binding, actor override, or legal body. Until that reciprocal contract
exists and drift tests pass, resume is unavailable rather than routed through current T075. Private-caller
authentication is transport-only. No request or response carries e-mail/account/continuation/intent/provider
ids, no status/resume mints an account/session, and invalid/dead/unlinked authority is the same unavailable
oracle. This avoids both a second bearer table and a second payment state machine while retaining exact
mailbox ownership, TTL, binding, replay, and CSRF controls.

**Safety consequence**: public status/timing/body cannot reveal whether the submitted mailbox already
exists. The durable continuation may branch only after canonical lookup under admission controls; the
  branch is disclosed through the mailbox (login versus payment continuation), while the synchronous caller
  receives one neutral result. Existing-account lookup may commit the one notification login continuation
  but no payment-provider checkout/charge, domain, or ledger effect.

A pure `/v1/auth/login` request for an unknown mailbox is not an acquisition and therefore creates no
`identity_continuation` or action-intent row. Mailbox-controlled verification consumes only that login token
and returns private `account_required`, with a normal public-marketplace link but no preauthorized payment
action or continuation cookie. This prevents the former body-only `continue_payment` dead end. A later
purchase begins a distinct signed-out acquisition and atomically supplies one frozen intent.

## R8 — Cross-device code is unresolved

**Decision**: GATE-002 chooses same-browser request binding or informed cross-device link confirmation
for Feature 007. Numeric-code login is deferred to a separate spec because it requires its own complete
credential/attempt/delivery/API/UI/security contract. Either link mode keeps token GET scanner-safe and
the clean page shows the canonical target mailbox with explicit continue/cancel before consumption.

**Conflict**: Research flow (i) promises a cross-device one-time code; current browser/API flow
supports only a clickable token link. Strict same-browser binding blocks cross-device use, while an
unbound forwarded link enables login CSRF unless the target identity and consent are explicit. A
code cannot be added safely without entropy, attempt, expiry, display, rate, and enumeration rules.

## R9 — Launch posture as two process-level CI jobs

**Decision**: Keep compatibility and launch postures as separate named jobs (or matrix entries that
produce separate runners/databases/processes). Explicitly set `EVER_NOW_REQUIRE_AUTH=0` and `1`. Run the
launch job with release Rust binaries plus the production web artifact/private provider sink, and
run both jobs with explicit actor fixtures.

**Why**:

- The flag is read once at boot. Mutating `AppState` in a Rust test proves handler branching but not
  environment-to-process wiring.
- Exact local launch run: 42 tests passed, 32 failed; all failures were anonymous setup helpers
  receiving 401, not evidence that 32 product features broke.
- A helper that silently logs in erases the negative proof. Each test must choose guest, seller, or
  buyer identity.
- Compatibility mode remains a deliberate path until retired, so it needs its own known-good proof.

CI evidence requirements:

- `forbidOnly: true`, retries zero, no `skip`/`fixme` in required selection;
- a reviewed/version-controlled expected-ID plus actor manifest per posture generated from the exact
  candidate, not a hardcoded count of `*.spec.ts` files or static test declarations. The committed
  manifest and digest determine that cardinality after parameterized cases are expanded;
  independent of Playwright enumeration; the executed JSON report must exactly match it, with one
  terminal passed result per expected instance, no missing/extra/listed-only/skipped/interrupted/flaky/
  unexpected result, zero root/report errors, and stable distinction for loop tests on one source line;
  parser controls derive `N` from the reviewed manifest and prove `N` passes, `N-1` fails, zero-result
  fails, skipped fails, a same-cardinality actor-class mutation fails, and loop IDs do not collapse;
- posture-labelled JUnit/blob output;
- artifacts with `always()` and failure on missing report;
- separate test DB, freshly built exact checkout, launch boots `--release` API/worker/CLI plus the
  production web artifact and private capability-protected synthetic mail sink;
- signed-in positive; signed-out acquisition existing/new-neutral 202 with one bounded intent and at most the one
  permitted notification-outbox/mail continuation, but zero payment-provider checkout/charge, direct domain, or
  ledger effect; v2 refusal/appeal signed-out/body/token/continuation 401 with distinct persisted buyer/seller
  current-session positives, an audited staff-decision positive, reason-free legacy-resolve 410, and malformed/
  dead 401 without demotion.

**Rejected**:

- Only launch posture: loses compatibility controls before the path is deliberately retired.
- Only compatibility posture: cannot be release evidence.
- One process with flag toggled: does not prove boot configuration and risks shared DB/state.
- Auto-auth every helper: makes anonymous refusals untestable.

## R10 — Guest-money cutover

**Decision**: First deploy a capability-marked writer that checks one database `guest_write_gate` in
the same transaction as every compatibility guest money write. After every public writer proves that
capability, transactionally close/increment the gate epoch, drain, and only then audit and satisfy
GATE-003 before rolling launch posture.

**Why**: Under launch posture, a slot whose buyer is an arbitrary guest string cannot be proven by
an account session. Mapping it by string/e-mail guess could transfer money rights. Auditing while an
old/compatible writer remains open is a TOCTOU bug: zero can become non-zero before rollout. A shared
transactional gate makes a racing write either pre-epoch and audited or post-epoch and refused.

## R11 — Retention and observability

**Decision**: Add bounded, idempotent batch cleanup for expired token/session/admission state; use
non-PII metrics and redacted logs. Final durations require GATE-005.

**Why**: Unbounded credential/admission state expands public-query cost and data exposure. Cleanup
must not block login with a large delete or remove current windows. Operational proof needs admitted
and refused counts, retry reasons, mail backlog age, cleanup lag/failure, and auth posture without
address/token labels.

**Rejected**:

- Retain forever: unbounded query/storage and data minimization failure.
- Delete synchronously on login: public latency and lock amplification.
- Raw address as metric label: PII plus cardinality explosion.

## R12 — Performance evidence

**Decision**: Seed at least one million expired records, capture `EXPLAIN (ANALYZE, BUFFERS)` for a
synthetic key, and prove current-window bounded access. Also drive 1,000 concurrent distinct address/
source requests with the provider/global circuit enabled and record DB lock-wait and endpoint
p50/p95/p99, throughput, timeouts, and errors against the declared launch capacity budget. Run the
same-address exact concurrency control repeatedly.

**Why**: Constitution V requires scale evidence. A green sequential unit test does not prove public
endpoint cost or race safety; one locked provider/global scope can serialize otherwise independent
addresses, so million-row query shape alone cannot establish capacity.

## R13 — Production delivery and credential payload

**Decision**: D13 fixes production delivery as hosted Novu configured with Resend. Keep provider
vocabulary inside the existing `ever-now-plugin-notifications-novu` REST adapter behind
`ever-now-notifier-api::Notifier`; auth emits one addressed transactional outbox/effect and never calls
Novu or Resend. The exact `auth-magic-link-v1` workflow is email-only, critical/non-suppressible, and
contains no digest, delay, preference, unsubscribe, in-app, push, chat, or webhook step. Its active
primary email integration is `providerId=resend`; direct Resend delivery is forbidden. A fresh opaque
per-credential subscriber id and the current canonical recipient prevent a stale hosted subscriber
record from redirecting an unknown-account link.

The workflow runs in a dedicated Novu auth environment with no outbound-webhook integration unless a
provider-supported exact per-workflow exclusion is tested fail-closed. Resend click and open tracking
are both disabled and the template has no external image/font/script/style assets: click tracking
rewrites the bearer URL, while engagement tracking/webhooks create additional credential/PII processor
records. Only Novu's separately signed inbound Resend activity webhook may supply GATE-005-bounded
non-engagement sent/delivered/delayed/bounced/rejected/complaint lifecycle state for reconciliation.

Novu's API idempotency must be explicitly enabled per organization. A completed or error response is
cached for 24 hours, an in-progress duplicate returns 409 with `Retry-After`, and a same key with a
different body returns 422. Therefore persist a stable <=255-byte logical `transactionId` separately
from each HTTP attempt's <=255-byte `Idempotency-Key`, `novu-trigger-json-v1` format version, and
immutable exact-byte digest. That serializer fixes UTF-8 JSON member order (`name`, `to{subscriberId,
email}`, `payload{loginUrl}`, `transactionId`), punctuation, escaping, and no BOM/whitespace/newline.
After restart it reconstructs bytes from persisted ids plus the HMAC-verified recipient and HPKE-
validated link, then constant-time compares the digest before I/O. Plaintext request bytes are not
persisted; each serializer remains executable while an attempt references it, and unknown/cross-
version byte drift quarantines. Only replay of an ambiguous/in-progress attempt reuses that exact
attempt key/body. Because a definitive error is
cached longer than the 15-minute credential, it becomes terminal no-send and the user requests a fresh
link; a second attempt key for the old credential is forbidden. The 24-hour cache and the billing-tier-
dependent transaction-id retention must each be greater than or equal to the configured attempt horizon.

The transport boundary is conservative and executable: DNS/connect/TLS failure before invoking the
request writer is the only proven-prewrite class and retries the same journaled key/body. Once the writer
is invoked, partial/full write, timeout, EOF, cancellation, proxy 5xx, or invalid/missing response may
have reached Novu and therefore uses exact-key/body reconciliation/replay or `delivery_unknown`, never a
new key. A valid 2xx receipt accepts; 409 honors `Retry-After` with the same key; 422 mismatch and config
401/403 are definite non-acceptance/readiness failures; 429/5xx is terminal only with authoritative
cached/no-workflow proof and otherwise remains on the same-key ambiguous path.
The signed count is a hard bound on external call starts, not an array cursor. A final locked guard
increments `provider_invocations_started` before every call/replay; committed slots are never refunded
after crash or prewrite failure. Invocation `k<count` may schedule exact `backoff[k-1]` from DB outcome
time, while invocation `k=count` reads no array element and permits only reconciliation. Thus count 1
with an empty schedule makes exactly one call and no fault path can produce an unbounded tight loop.
The trigger response's transaction id/activity link is only acknowledgement. Authoritative adoption
uses transaction-filtered notification/message state and persists the Novu transaction id plus e-mail
message id/status/provider id; normalized Resend activity events may refine delivery state.
Hosted Novu retains trigger request bodies, payload, subscriber data, workflow execution, and message
content, so it and Resend are credential/PII processors under GATE-005. Runtime reconciliation
minimizes/discards returned sensitive fields; evidence uses only the adapter's redacted receipt and
never queries or uploads Activity Feed content. Region/access/retention/subscriber+message deletion,
SPF/DKIM, and Resend domain warm-up are launch evidence.
Every API-request, idempotency, subscriber, transaction, notification, message-content, and activity-
event object is governed by its signed anchor/maximum/deletion/evidence class and one canonical strict
provider-deletion proof. Configuration export is not deletion proof; each object proof must authenticate
the provider-wide mode/evidence method selected at the policy top level (this version permits no per-class
mixture),
the exact environment/class/object digest, due/effective/observed instants, policy, audit role, verifier,
method, and outcome without importing provider content. Missing or late proof blocks launch.

Constitution VIII still requires `docker compose up` to be the app plus Postgres and nothing else.
The provider-neutral port therefore also has a built-in local maildrop adapter for the compose default:
it atomically writes one credential file beneath a host-mounted 0700 directory with mode 0600,
non-secret name, no stdout/public route, and TTL cleanup. It is permitted only for an explicitly
local/non-public composition and fails readiness on public/non-loopback deployment. This is not an
alternate hosted production e-mail provider and does not weaken D13; it makes a fresh self-host able
to retrieve its first login credential/link without adding Novu/Resend as required services. For an
unknown mailbox this is delivery-only: pure-login verification returns `account_required` and creates no
continuation/account/session. A separate signed-out acquisition may create the Feature-007-owned frozen-
intent continuation but still cannot create an account/session until Features 009/010/012 provide the exact
qualifying paid/legal onboarding lane. Only an
explicitly eligible synthetic-account fixture can exercise session consume inside Feature 007.

**Note (D105)**: "pure-login verification returns `account_required` and creates no
continuation/account/session" above is the reading D105 binding constraint 1 flags, and so is "still cannot
create an account/session until Features 009/010/012 provide the exact qualifying paid/legal onboarding
lane". Whether a sign-in link may create an account is **OPEN**; see the
D105 note beside `spec.md` FR-014.

For login credential issuance/retrieval to be genuinely one-command, the app entrypoint atomically bootstraps one persistent
host-only 0700/0600 versioned bundle for admission digest, request-binding-grant HMAC, private-web-caller
capability, X25519 HPKE, recipient HMAC, web-intent AES, the immutable 32-byte installation nonce, and
independent random Postgres bootstrap/migrator/issuer/delivery credentials plus a credential-free
NOLOGIN object owner. Postgres waits for its file and remains internal-network-only; a one-shot
fixed-identifier bootstrap process uses a temporary bootstrap-owned function with a bound,
exact-base64url43-validated password and server-side `format('%L', ...)` quoting for utility role DDL;
the function is immediately revoked/dropped. It creates a NOINHERIT migrator that must explicitly `SET ROLE` to the object
owner, then drops bootstrap/migrator projections before runtime, which receives only issuer/delivery
discrete connection settings and password-file paths. Checked-in
or default `ever_now` credentials and secret URL/password environments are rejected. Manifest-last fsync/
atomic-no-replace publication (or a safe same-filesystem link/unlink equivalent), exact `EEXIST`
owner/mode/length/hash adoption, immutable installation-local ids, concurrency-safe creator
election, restart reuse, and least-privilege process projections prevent split/ephemeral key state;
partial/lost/wrong-mode state fails instead of regenerating. Key material never uses environment
values or logs. This automation exists only in the exact official loopback compose posture. Its
canonical web origin may be HTTP only at `localhost`, `127.0.0.1`, or `[::1]` with optional port;
deployed/public postures require approved HTTPS plus externally injected secret files.

Treat the magic link inside the mail queue as credential material. Use RFC 9180 HPKE
Base mode `DHKEM(X25519,HKDF-SHA256)/HKDF-SHA256/ChaCha20Poly1305`, exact versioned info/AAD bytes
defined in FR-043, and fresh OS-CSPRNG encapsulation per row. Implement it only with the exactly
pinned [`hpke` 0.14.0](https://github.com/rozbb/rust-hpke/tree/v0.14.0),
`default-features = false`, features `alloc,getrandom,x25519,chacha`; it is MIT/Apache-2.0, requires
Rust 1.85, supports the fixed suite at compile time, and has upstream RFC known-answer vectors. Do not
use its `danger` module and do not hand-roll HPKE from lower-level primitives. The crate reports no
paid formal audit (an older release received a Cloudflare review), so exact RFC vectors, malformed/
low-order/wrong-key controls, the locked dependency graph, and current advisory/license review remain
launch gates rather than being replaced by an “audited” claim. The issuer receives only the delivery
public key plus active recipient-digest key, discards raw link/sender context, and its seal-only DB role
cannot select encapsulated key or ciphertext; only the delivery private-key role can open stored history.
Before open/send, delivery recomputes the versioned recipient HMAC from canonical `to_email` with the
referenced retained digest key and constant-time compares it, so changing the plaintext destination
alone cannot redirect a live bearer link.
Ordinary views are redacted. One active public seal key plus a decrypt-only retained private-key set
keyed by immutable id remains until every referenced row is gone, so K1 is not lost when K3 arrives.
The production sender uses a durable lease/attempt journal plus stable provider idempotency key/receipt,
adopts/reconciles ambiguous outcomes, and—when authoritative reconciliation is unavailable—moves to
`delivery_unknown` instead of blind retry. A DB-time pre-send barrier requires enough lifetime for the
provider deadline plus useful post-acceptance time. Deterministic CI uses the private sink; release also
requires a secret-safe selected-adapter staging smoke to an operator-controlled synthetic inbox, because
the sink cannot prove provider configuration/semantics. Payloads purge per GATE-005.

**Why**: At the reviewed commit, no sender drains login mail outside the development mailbox. The
existing specification's “raw token never appears in the database” claim is false because the mail
body intentionally contains the link. Token/mail transactionality is valuable, but it creates one
sensitive-at-rest delivery payload that needs an explicit lifecycle.

**Rejected**:

- Call provider inside login transaction: external timeout ambiguity cannot be atomically committed
  with Postgres.
- Log/return link for operations: turns diagnostics into credential distribution.
- Keep plaintext body forever after send: unnecessary credential exposure and unbounded PII.
- Blind retry after provider timeout: may send the same live bearer link more than once; quarantine
  an unknowable outcome until expiry or provider-proof-only adopt/retry/terminal-suppress resolution.
- Give the API the delivery symmetric/private key: it could decrypt every queued credential after
  compromise; use the fixed seal-only RFC 9180 public-key suite instead.
- Compose X25519/HKDF/ChaCha manually: protocol validation, low-order handling, labeled extract/expand,
  nonce sequencing, and serialization are security boundaries already implemented/tested by the
  pinned maintained RFC library.
- Plaintext/restricted-column convention without AEAD/key lifecycle: ordinary DB compromise or broad
  query access still yields live credentials.
- Treat the private CI sink as production-adapter proof: it verifies Ever Now's deterministic sender
  contract but not hosted Novu/Resend authentication, workflow/integration shape, idempotency/
  transaction retention, message receipt/recipient, SPF/DKIM, or actual inbox arrival.
- Call Resend directly from the worker: violates D13 and leaks provider vocabulary around the
  provider-neutral `Notifier` seam.
- Put a bearer login link through D13's ordinary multi-channel fan-out or digest/preferences: another
  channel leaks the credential, while delay/suppression can consume most or all of its short lifetime.
- Use the ordinary `notifier-log` stdout fallback for login credentials: violates the token/log ban;
  the one-command composition needs the private maildrop instead.

## R14 — Deployed browser and dev-door boundary

**Decision**: Add an explicit trusted proxy/origin contract, deployed-HTTPS posture-cookie test,
CSRF/origin defense, private/no-store responses, and two independent dev-door barriers: production
image/API posture plus public web-proxy refusal. The token GET is non-mutating, `no-referrer` and
third-party-free; access logs redact its query; it seals an encrypted HttpOnly intent and redirects
to a clean explicit-POST confirmation page that visibly identifies the target mailbox before any
consume/session operation. The intent uses the exact `ever-now-web-intent-aes256gcm-v1` binary envelope
  and AAD from FR-037 through Node Web Crypto AES-256-GCM: fresh 12-byte nonce; authenticated canonical
  origin plus local/deployed posture, confirmation path, purpose, expiry, and optional request nonce;
  one active seal key plus an
immutable-id retained decrypt-only set until maximum expiry; fail-closed parsing with no fallback.
Node Web Crypto is already provided by the runtime, is permissively usable, and avoids custom crypto
or a new library. Launch E2E boots the production web artifact and gets mail from a private
capability-protected synthetic provider sink, never the public dev-mail route. Local HTTP eligibility
requires the effective web/API/proxy/database listeners and Compose publications to be loopback-only;
URL spelling or localhost DNS alone is insufficient, and wildcard/nonloopback/other-interface
reachability fails readiness.

**Why**:

- API loopback binding does not protect `/v1/dev/mail` when the public web server proxies `/v1` to
  that loopback process.
- Cookie `Secure` and trusted source cannot be decided from spoofable forwarded headers.
- Private SSR renders account e-mail, so caching is a data disclosure boundary.
- SameSite=Lax helps cross-site POSTs but a documented origin/CSRF rule is needed for the complete
  cookie-authenticated mutation surface.
- URL credentials otherwise leak through referrers, history, proxies, analytics, and artifacts;
  immediate GET consumption also lets mail-security scanners invalidate or redeem a link.
- A dev-server/private mailbox shortcut cannot prove the production web proxy both blocks the dev
  route and completes login; a private provider-harness channel resolves that evidence conflict.
- A hand-rolled cipher/envelope or an unversioned framework cookie cannot prove field/audience/key
  lifecycle behavior; the established runtime primitive plus exact parser vectors does.

## R15 — Handle policy is approval-gated and currently inconsistent

**Decision**: GATE-007 must choose allocation/payment/soft-hold/eligibility, final grammar, and one
reserved registry. Race safety and drift tooling can be built first; current free direct claim must
not be called complete by default.

**Why**: Product research describes first-successful-payment allocation and soft holds; current code
allows any verified-login account to claim a free handle. Current Rust grammar permits a trailing
hyphen while research requires an alphanumeric end, and Rust/web reserved lists are independent.
Those are product decisions, not safe refactors.

## R16 — Canonical discovery and reciprocal contracts are release inputs

### Confirmed repository facts

- Installed Spec Kit discovery and Feature 008 trace validation scan root `specs/*/spec.md`; a package that
  exists only under `.specify/specs/` is not a canonical release input.
- Feature 007's v1 money-route overlay preserves current dispute/resolve 200 bytes. Current Feature 010 T075
  is a public actor/operation inspection surface, not mailbox continuation authority.
- Feature 011 consumes a future exact `F010-IDENTITY-CONTINUATION-PORT-v1`, requires a stable account-created
  source event for its inbox/evidence relation, and blocks post-slot activation until Feature 007 publishes
  `identity-write-route-inventory-v2-slot-refuse-v1`.
- Feature 012 publishes the target refusal, seller appeal, staff decision and legacy resolve tombstone route
  semantics. Feature 008 owns canonical evidence schemas, exact-SHA bundle layout, and exact-success aggregate.

### Product law and rulings

- Signed-out acquisition may collect e-mail and create an account only after successful charge; a known
  mailbox starts no charge. Feature 007 remains sole account/session/mailbox-continuation owner.
  - **Note (D105)**: "create an account only after successful charge" is the ruling's words
    (an account is created after payment) only if it does not also mean a sign-in link may not create
    one, which is the reading D105 binding constraint 1 flags. Whether a sign-in link may create an
    account is **OPEN**; see the D105 note beside `spec.md` FR-014.
- Timely buyer refusal immediately auto-refunds, seller contest becomes a staff appeal, and legacy manual
  resolution is not the target flow. No remediation may invent an alternate payment, appeal or account authority.
- Under D87 and D109, refusal/appeal creation has no evidence, bytes never cross these boundaries, and later
  evidence is typed normalized links, bounded free text, or dispute evidence files through Feature 027. D88 makes retired handles reason-free
  public 410, requires a distinct audited staff capability for release, forbids reserved release, and gives a
  reissued handle no prior identity/history/feedback/rank/sales.
- The legacy package must remain additive/reversible rather than being deleted or moved.

### Proposed implementation selected by this package

- Make root `specs/007-identity-magic-link/` authoritative and retain a byte-identical legacy mirror with a
  complete file-set/hash drift guard plus an omission known-bad control.
- Publish strict descriptor schemas and positive/negative fixtures for the v2 route generation, exact Feature
  010 port, immutable account-created source event, D88 handle retirement, and Feature 008 evidence composition.
- Split private web-caller operations into an internal-server OpenAPI document so public client generation
  cannot discover them.
- Keep handle release unavailable pending Feature 011 reciprocity and encode the D87/D109 evidence posture in
  the route descriptor (bytes and client storage locators rejected; server-issued Feature 027 upload ids on
  seller appeal evidence allowed once Feature 027 is approved) rather than adding identity- or appeal-owned
  upload/release authority.

### Rejected alternatives

- Let legacy discovery count: hides canonical omission and contradicts Feature 008's root scan.
- Reinterpret v1 200 fields as v2: permits mixed-generation handlers and unsafe rollback ambiguity.
- Alias the old continuation name or T075: creates two signatures and lets browser-selected operation identity
  substitute for Feature 007 mailbox authority.
- Write Feature 011 evidence after account commit: leaves an unrecoverable crash window and a second writer.
- Keep private operations in the public OpenAPI with only a custom extension: generators can still discover
  and publish callable operations.
- Keep T104-T106 ad hoc JSON: can bypass Feature 008 schema, exact-SHA and terminal-result failures.
- Infer retired/reserved release from login or claim authority: violates D88 and bypasses the required audited
  Feature 011 action.
- Preserve history on reissue, or accept appeal file bytes at this boundary instead of Feature 027 upload ids:
  violates D88/D109 and creates privacy and identity-confusion risk.

## Source Map

- Decisions: [D12 auth and D13 notifications](../../../docs/architecture/backend-crates.md);
  D12 contributes the Rust-native in-house auth boundary and D13 contributes the hosted Novu-now,
  self-host-later delivery boundary.
- Reuse/license ruling: [D63 reuse](../../../docs/architecture/stack-and-licensing.md);
  it permits reusing Ever's own earlier auth code, while retaining dependency-license and
  provenance checks. It does not supply an implementation-quality finding.
- Handle-marketplace clarification: [C02 handle marketplace](../../../docs/product/pages-and-ia.md);
  it keeps short/premium handles reserved and secondary handle trading deferred, which constrains
  GATE-007 and prevents current free-claim behavior from being treated as the settled marketplace.
- Product flow and notification architecture: [personas and flows](../../../docs/product/personas-and-flows.md),
  especially returning-user flow (i) and the transactional notification catalogue; implementation
  boundaries are mapped in [backend crates](../../../docs/architecture/backend-crates.md).
- Primary provider contracts: [Novu trigger event](https://docs.novu.co/api-reference/events/trigger-event),
  [API idempotency](https://docs.novu.co/api-reference/idempotency),
  [notification event schema](https://docs.novu.co/api-reference/notifications/notification-event-schema),
  [message schema](https://docs.novu.co/api-reference/messages/message-schema),
  [Novu activity tracking](https://docs.novu.co/platform/integrations/email/activity-tracking), and
  [Novu Resend manual activity setup](https://docs.novu.co/platform/integrations/email/activity-tracking/manual-configuration/resend)
- Primary Resend tracking/delivery contracts: [domain click/open tracking](https://resend.com/docs/dashboard/domains/tracking),
  [deliverability insights](https://resend.com/docs/dashboard/emails/deliverability-insights), and
  [transactional auth e-mail deliverability guidance](https://resend.com/docs/knowledge-base/how-do-i-maximize-deliverability-for-supabase-auth-emails)
- Derived product docs: `docs/product/personas-and-flows.md`, `docs/product/pages-and-ia.md`
- Current implementation: `crates/auth/src/lib.rs`, `crates/api/src/auth.rs`,
  `apps/web/src/server/session.ts`, `apps/web/src/routes/login/**`
- Current tests: `crates/auth/tests/identity.rs`, `crates/api/tests/require_auth.rs`,
  `apps/web/e2e/login.spec.ts`, `apps/web/e2e/authed-bid.spec.ts`
- Launch harness: `.github/workflows/ci.yml`, `apps/web/e2e/global-setup.ts`,
  `apps/web/e2e/helpers.ts`, `apps/web/playwright.config.ts`

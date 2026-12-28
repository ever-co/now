# Feature Specification: Identity, Magic-Link Login, Sessions, and Launch Auth

**Status**: Correction draft — reconciled against rulings D77–D100: GATE-001, -003,
-005 and -007 are partly ruled (residuals named under each), GATE-002, -004 and -006 are still unruled;
implementation exists, but the concurrency, retry, retention, dual-posture E2E, and remaining approval
gates below are not all verified

**Input**: Rulings D12 and D13; D63; C2; product pages/IA; the
access-gate requirement; a review of the existing implementation

## Product Boundary

Ever Now uses an in-house Rust/axum identity service. Magic-link e-mail is the only human login in the
MVP. There are no passwords. A browser session is an opaque bearer credential stored in an
HttpOnly cookie on `now.ever.co`; the web server forwards it to the Rust API. A verified account may
claim one root-namespace handle and then own seller actions. Agent API keys and capability scopes
are named by D12 but are a later feature, not a hidden part of this specification.

Identity is a core concern under Constitution I: every action layer and money plugin consumes the
same account/session result. Mail delivery remains outside identity. Identity writes the login
message into the transactional outbox/event envelope and the existing `ever-now-notifier-api`
`Notifier` port drains it through `ever-now-plugin-notifications-novu`. D13 fixes the MVP adapter as
hosted Novu with its e-mail integration `providerId=resend`; the auth crate never imports the plugin
or calls Resend directly. Unlike ordinary notification fan-out, a bearer login link is requested on
the e-mail surface only: no in-app, SSE, push, or webhook copy may contain it. A production sender
does not exist at the reviewed commit, so this exact adapter path is an explicit launch dependency
rather than presumed plumbing.

This correction distinguishes three things that the previous narrative conflated:

1. **Owner-ratified product behavior**: Rust-native magic links, session cookies, later agent
   capabilities, one public domain, and the handle namespace.
2. **Engineering safety requirements**: token hashing, atomic admission, DB time, bounded state,
   neutral errors, deterministic concurrent tests, and dual-posture CI.
3. **Decisions still required**: legacy account/handle eligibility (account birth is now ruled
   payment-only); same-browser versus informed cross-device verification; legacy guest-money disposition
   (future anonymous initiation is now ruled as an e-mail-bound payment continuation, never an unowned
   guest effect); alias plus rejected/colliding legacy addresses;
   local and hosted-processor TTL/retention/access; quotas/trusted source; and handle allocation,
   grammar, reserved names, plus legacy handles (GATE-001..007).
   - **Note (D105)**: "account birth is now ruled payment-only" is SPEC's reading
 of the payment-creates-the-account ruling, not the ruling's words, which say an account is created after payment and do not say payment is the only way or that
     a sign-in link may not create one (D105 binding constraint 1). Whether a sign-in link may create an
     account is **OPEN**, so account birth is a decision still required too;
     see the D105 note beside FR-014.

## User Scenarios & Testing *(mandatory)*

### User Story 1 — Request a Link Without Becoming an Oracle (Priority: P1)

A returning person enters an e-mail address and always receives a neutral confirmation. A valid
request atomically creates one hashed, short-lived login token and one mail-outbox row. Repeated,
concurrent, or distributed requests cannot exceed the configured allowance or overwhelm the mail
provider, and a refusal tells a legitimate caller when it may retry without revealing whether an
account exists.

**Why this priority**: This is the only human entry door. Without atomic abuse control, anyone can
make Ever Now mail a third party faster than the configured limit.

**Independent Test**: Against real Postgres, release 32 same-normalized-address requests from two
independent pools at one barrier with an allowance of five. Exactly five requests, five token rows,
and five mail rows succeed. Repeat for known and unknown addresses and compare the public response
shape. Advance only the application clock and prove the database-anchored window is unchanged.

**Acceptance Scenarios**:

1. **Given** a plausible known or unknown address below all budgets, **When** login is requested,
   **Then** the caller receives the same neutral success shape and token plus mail commit together.
2. **Given** 32 concurrent requests for one normalized address with limit five, **When** they cross
   the admission barrier, **Then** exactly five are admitted and exactly five token/mail pairs exist.
3. **Given** the address or trusted-source budget is exhausted, **When** another request arrives,
   **Then** no token or mail is written and the neutral structured 429 carries `Retry-After` derived
   from the same database decision; if several scopes are exhausted, it names the latest safe retry.
4. **Given** two application replicas with different wall clocks, **When** both request links,
   **Then** clock skew neither bypasses nor lengthens the database-owned window.

---

### User Story 2 — Verify Once and Hold a Safe Browser Session (Priority: P1)

A person follows the mailed link on the web origin. That GET is non-consuming: it validates/seals a
short-lived HttpOnly verification intent and redirects to a clean confirmation URL so mail scanners
cannot burn the link or mint a session. The no-store confirmation visibly names the canonical target
mailbox and requires an explicit “Continue as …” POST or cancel. Same-browser request binding versus
cross-device confirmation follows GATE-002. For an existing eligible account (including one created by
settled payment), only that informed same-origin POST consumes the token, mints a session, and returns a
secure cookie. For an acquisition-linked unknown mailbox it leaves the token live and reuses the bounded
Feature-007-owned payment continuation that already contains one frozen action intent. A pure-login token
for a truly unknown mailbox is instead consumed and returns private `account_required`; it creates no
continuation, action intent, authority cookie, account, or session. Unknown/expired/consumed/malformed links share one
failure. A live session identifies one account until expiry/logout; dead credentials never become guest.

**Why this priority**: A magic link is a credential. Replay, token leakage, ambiguous credential
precedence, or guest demotion would compromise every protected money action.

**Independent Test**: Drive `/login → /login/check → token GET → clean confirmation POST →
/dashboard` in a real browser and inspect cookie attributes without printing credentials. Prove a
mail-scanner/prefetch GET leaves the token live and creates no session, then race two deliberate
POSTs for an eligible account: exactly one creates a session. Separately, two acquisition-linked unknown-
mailbox tokens reuse one frozen-intent continuation, remain unconsumed, and mint no account/proof/session
until settlement; two pure-login unknown tokens each terminally return `account_required` and create zero
continuations. Reuse, expiry, revocation, unknown token, and equal/different
dual credential headers all fail with the specified neutral contract.

**Acceptance Scenarios**:

1. **Given** a fresh unconsumed token, **When** a scanner fetches the link without submitting the
   clean confirmation form, **Then** no token, account, or session state changes; only a sealed
   browser intent may be created.
2. **Given** a fresh unconsumed token for an existing eligible account, **When** two clients explicitly confirm concurrently, **Then**
   one and only one succeeds and the other receives the same answer as an expired/unknown token.
3. **Given** a fresh acquisition-linked token for an unknown mailbox, **When** it is explicitly confirmed,
   **Then** it returns private 202 `continue_payment`, remains live/unconsumed, reuses exactly its one
   frozen-intent continuation across retries, and creates no account, proof, or session before qualifying
   capture settlement. **Given** a pure-login token for a truly unknown mailbox, the same deliberate POST
   consumes only that token, returns private `account_required`, and creates no continuation or authority.
   - **Note (D105)**: both halves of this scenario, like the matching sentences in the story
     and its Independent Test above, rest on the reading D105 binding constraint 1 flags. The pure-login
     half has a truly unknown mailbox's sign-in token return `account_required` and create no account;
     the acquisition-linked half has an unknown mailbox's token create "no account, proof, or session
     before qualifying capture settlement". Whether a sign-in link may create an account is **OPEN**
; see the D105 note beside FR-014, which holds all of FR-014 until it is decided.
     Neither half is built or accepted until then.
4. **Given** a successful web-origin verification, **When** the response is inspected, **Then** the
   session exists only as a raw HttpOnly cookie/client response and as a hash at rest.
5. **Given** an expired, revoked, or unknown session credential, **When** a protected route is
   called, **Then** it returns 401 and never falls through to a guest identity; multiple credential
   shapes are a distinct 400 ambiguity and no principal is selected.
6. **Given** logout is submitted more than once, **When** the requests complete, **Then** confirmed
   database revocation is idempotent and only a confirmed response clears the posture-specific session
   cookie (`__Host-ever_now_session` on deployed HTTPS; `ever_now_session` on official loopback HTTP); if revocation
   returns 503, the verification intent clears but the exact host-only HttpOnly session cookie is
   retained for a retry, logout is reported unconfirmed, and no pending token is consumed or other-
   account session minted.
7. **Given** a browser already has a live session for account A, **When** it follows a valid link for
   account B, **Then** Ever Now does not consume the link, replace the cookie, or switch principal until
   the person explicitly signs out and deliberately submits the preserved confirmation again; a
   same-account confirmation consumes the link, revokes the old session, and mints/replaces it with a
   new session for the same account.
8. **Given** a token-bearing verification URL, **When** verification succeeds or fails, **Then** the
   browser lands on a clean URL and no referrer, history entry, proxy log, telemetry, or third-party
   request contains the token.
9. **Given** an unauthenticated browser follows another person's forwarded login link, **When** the
   clean page renders, **Then** it visibly identifies the target mailbox and creates no session;
   cancel leaves the token/account/session unchanged, while cross-device continuation is possible
   only if GATE-002 explicitly permits that informed flow.
10. **Given** an acquisition-linked unknown-mailbox verification token already linked by Feature 007 to one immutable action intent,
    **When** the same mailbox-owned browser opens clean `/login/continue` or submits its same-origin
    resume form, **Then** a purpose-separated HttpOnly envelope plus the original live token and exact
    binding authorize only a coarse status/idempotent resume of that mapped intent; no account/session,
    raw intent/provider id, operator substitution, or second provider operation is possible, and every
    invalid/dead/unlinked case renders the same private unavailable state.

---

### User Story 3 — Claim One Durable Seller Identity (Priority: P1)

A verified account claims one available root-namespace handle. The handle is the durable seller
identity used by profiles, listings, rank claims, and ownership checks. Races converge at the
database uniqueness boundary; an account cannot claim a second handle and a taken handle cannot be
rotated or silently transferred.

**Why this priority**: Money and public history must resolve to one stable owner, not to a name a
request body supplied.

**Independent Test**: Race two accounts for the same valid handle and race one account for two
handles. In each race exactly one claim commits. Reserved/malformed names never query as sellers,
and subsequent seller writes derive identity from the session rather than the body.

**Acceptance Scenarios**:

1. **Given** a live eligible account and an available valid handle, **When** it claims the handle,
   **Then** the claim commits once and subsequent `me`/dashboard reads return it.
2. **Given** two eligible accounts racing for one handle, **When** both submit, **Then** one wins and
   the loser receives a stable non-secret conflict.
3. **Given** a handle-owning account, **When** it names a different seller in a write body,
   **Then** the session identity wins or the request is refused; the body cannot transfer ownership.

---

### User Story 4 — Close Unowned Writes Without Blocking Signed-Out Acquisition (Priority: P1)

Before release the access gate may permit synthetic legacy guest fixtures. In target posture,
`EVER_NOW_REQUIRE_AUTH=1` closes every body-supplied identity/domain-effect lane. A signed-out acquisition
receives the same private-no-store 202 `check_email` response/timing for existing and new canonical
mailboxes and may create only one bounded immutable action intent plus its mailbox continuation. Existing
mailbox sends login and starts no payment-provider checkout/charge, domain, or ledger effect; new mailbox proceeds through Features
009/010/012 and only settled payment creates its account before the owned action. Presented malformed/dead
credentials remain 401 and never demote to signed-out continuation. Public reads remain anonymous. A
  post-purchase slot refusal is not an acquisition lane: it requires current authority resolving to the
  persisted legal buyer, and body buyer/login token/continuation authority cannot authorize it. The target
  v2 route set makes timely refusal a 202 Feature-015-owned auto-refund, adds seller appeal and staff-decision
  routes, and makes legacy `/resolve` a 410 zero-write tombstone.

- **Note (D105)**: "only settled payment creates its account" goes past the ruling's words,
  which say an account is created after payment and do not say a sign-in
  link may not create one; it is the reading D105 binding constraint 1 flags. Whether a sign-in link may
  create an account, including for a new mailbox that is mid-acquisition, is **OPEN**; see the
  D105 note beside FR-014.

**Why this priority**: A secure login feature has no value if a parallel unowned write path can move
money or mutate another seller; an authentication wall would also violate the payment-as-signup ruling.

**Independent Test**: Run the complete Playwright suite as two independently named CI jobs against
separate databases: legacy compatibility posture and target posture. Each target money journey includes a
signed-in success; each acquisition journey includes existing/new signed-out 202 response/timing equivalence with bounded-intent/mail-only
cardinality, exactly the permitted notification outbox/mail continuation, zero payment-provider checkout/
charge, direct domain, or ledger mutation, a dead-session 401, and eventual post-settlement
account/owned-action proof from adopted Features 009/010/012. Post-purchase dispute instead includes the
signed-out/body/token/continuation 401 zero-mutation matrix plus stored-buyer-session positive. Compatibility
preserves known legacy controls.

**Acceptance Scenarios**:

1. **Given** target posture and no credential plus a canonical payment-step e-mail, **When** a signed-out
   acquisition action is initiated, **Then** one neutral 202/check-email continuation is recorded while at
   most the one permitted notification outbox/mail effect may occur but no payment-provider checkout/charge, direct domain, or
   ledger effect occurs and existing/new mailbox responses are indistinguishable.
2. **Given** launch posture and a live session, **When** a buyer or seller acts, **Then** the stored
   account/handle comes from the session and the body cannot spoof it.
3. **Given** a presented but dead session in either posture, **When** a write is attempted,
   **Then** it is 401 rather than compatibility-mode guest demotion.
4. **Given** the target v2 post-slot routes, **When** legacy `/resolve` or the staff appeal-decision route is
   called, **Then** `/resolve` returns private/no-store 410 with zero mutation and the decision route requires
   the exact versioned staff capability; authentication alone never grants staff authority.
5. **Given** compatible public writers can still accept guest money, **When** launch cutover begins,
   **Then** a database-linearized gate closes guest writes before the exposure audit; a racing write
   either commits before the recorded cutover epoch and appears in the audit, or is refused.
6. **Given** a target-posture slot dispute, **When** the caller is signed out or presents only a body buyer,
   login token, or continuation-authority cookie, **Then** it receives 401 with zero slot/freeze/ledger/
   outbox mutation; only a live session whose account equals the persisted slot buyer may proceed.

---

### User Story 5 — Deliver Login Through the Production Adapter (Priority: P1)

A real user can receive exactly one still-live login link through the D13 `Notifier` → hosted Novu →
Resend production path, while a one-command local self-host can retrieve it from a private built-in
maildrop without another service. Restart, ambiguous provider outcome, recipient substitution,
near-expiry, key rotation, and least-privilege failures never duplicate or redirect the credential.

**Why this priority**: Mail delivery is the sole human entry path, so a launch build without a proven
production adapter is unusable.

**Independent Test**: Prove deterministic delivery/restart/expiry behavior against the private CI
sink, prove the compose-local private maildrop without stdout/public-route disclosure, then run one
secret-isolated hosted-Novu/Resend staging conformance to an operator-controlled synthetic inbox. Before
issuance, the isolated harness seeds that exact mailbox as a synthetic eligible account with the real typed
creation-proof shape and asserts no live payment/card/provider operation; this is a test fixture, not fresh
account birth. Its test controller alone reads the received message in memory, extracts the sole exact-origin link, and
completes inspect→clean confirmation→consume through the production web artifact before expiry; the
evidence collector receives only redacted outcome/timestamps.

**Acceptance Scenarios**:

1. **Given** hosted Novu/Resend staging and an operator-controlled synthetic inbox pre-seeded as an eligible
   synthetic account with the real typed creation-proof shape and no live payment/card/provider operation, **When** one credential
   row is delivered, **Then** its logical transaction and HTTP-attempt receipt are reconciled and
   exactly one still-live message arrives, its secret-isolated controller completes the real browser
   login, and no credential appears in logs or uploaded evidence.
2. **Given** a worker crash or ambiguous provider outcome, **When** delivery resumes, **Then** the
   same logical transaction and HTTP attempt key/body are reconciled/replayed/adopted or quarantined,
   and the live link is never blindly duplicated.
3. **Given** a substituted recipient, missing retained key, or insufficient remaining token lifetime,
   **When** a worker evaluates the row, **Then** it starts no provider call and records a non-secret
   terminal/quarantine reason.

---

### User Story 6 — Keep Identity Bounded and Observable (Priority: P2)

An operator can see admission, rejection, mail backlog, verification, session-health, retention, and
key-lifecycle signals without seeing raw tokens or e-mail addresses. Expired login/session/admission
and eligible terminal delivery state is removed or archived by an explicit bounded-retention process.
Query work stays bounded as history grows.

**Why this priority**: A rate limiter that scans an ever-growing credential table becomes its own
public denial-of-service path, and a token in a log/artifact is a credential disclosure.

**Independent Test**: Seed at least one million expired token/admission rows plus live and terminal
delivery boundaries, prove the login plan uses bounded scope/index work, run retention twice and after
interruption, and scan database queries, application logs, test artifacts, and metrics for raw values.

**Acceptance Scenarios**:

1. **Given** one million expired rows, **When** a new request is admitted, **Then** the decision
   reads/locks bounded current-window state and meets the declared latency plan.
2. **Given** expired auth state and GATE-005-eligible terminal outbox/attempt state, **When** retention
   runs twice, **Then** it is idempotent, bounded, observable, preserves live/ambiguous delivery, and
   cannot delete a live credential/window.
3. **Given** any success or failure path, **When** logs/metrics/artifacts and approved ordinary
   token/session/outbox views or queries are inspected, **Then** no raw login token, raw session token,
   or full e-mail address appears; separate privileged catalog/role evidence proves that necessarily
   sensitive owner-table columns remain inaccessible outside their restricted boundary.

## Edge Cases

- E-mail whitespace/case variants normalize to one address budget. Provider-specific `+`/dot alias
  folding is never guessed; it follows GATE-004. The MVP base grammar is the shared ASCII
  `ever-now-email-v1` contract; Unicode/IDNA/quoted/comment/domain-literal forms are rejected rather than
  normalized inconsistently by Rust, web, and OpenAPI.
- One quota scope accepts but a later scope refuses: the transaction rolls back every counter and
  creates no token/mail pair.
- The mail outbox write fails after admission: the whole transaction rolls back, including quota
  consumption, unless a later approved design explicitly meters attempted sends instead.
- A link is consumed on a different device from the request device: behavior follows GATE-002.
- Both `Authorization: Bearer` and `x-ever-now-session` are present, whether equal or different: reject
  ambiguity; never pick a winner by header order or accept intermediary duplication silently.
- A session expires or is revoked while a money mutation starts: session validation locks/reads the
  session in the same database transaction as the protected write. Whichever transaction linearizes
  first wins; a later authorization cannot write under the earlier session result.
- Launch flag changes while a process is running: it has no partial effect because the posture is
  read once at boot; readiness/diagnostics state which posture the process holds.
- Any guest-money exposure exists when launch posture is enabled—including listings/profiles, bids,
  rounds/winners, rank claims, slots, unresolved confirm/dispute, ledger, or outbox effects: activation
  is blocked until GATE-003's audit/migration/refusal rule is satisfied. The audit is taken only after
  every public writer has proved the guest-gate capability and the transactional gate has closed at a
  recorded DB epoch.
- The mail provider is unavailable or near its global ceiling: identity commits only the durable
  outbox fact. A provider timeout of unknown outcome is adopted/reconciled through the stable logical
  transaction plus exact HTTP-attempt key/body or quarantined as `delivery_unknown`; a definitive
  cached Novu error is terminal for that credential and no outcome is blindly retried into duplicate mail.
- Admission policy or digest-key configuration changes while replicas overlap: the database owns one
  active policy head, old writers fail readiness, and the one permitted active transition evaluates
  and records under both old and new budgets/keys until the longest horizon expires. An attempted
  `A -> B -> C` policy or `K1 -> K2 -> K3` digest transition before retirement fails closed; no version
  can silently reset a caller's budget.
- The development mail door is configured on a non-loopback bind or proxied by the public web
  process: boot/proxy fails closed. Loopback on the API is not sufficient when a web proxy exposes it.
- An HTTPS deployment receives spoofed `x-forwarded-proto`/source headers from an untrusted peer:
  they are ignored or rejected and cannot weaken cookie/source controls.
- A private SSR response contains the session e-mail: browsers and intermediaries receive
  `private, no-store`; a hostile origin cannot submit a cookie-authenticated mutation.

## Requirements *(mandatory)*

### Functional Requirements

#### Login request and abuse admission

- **FR-001**: The MVP MUST provide no password registration, password login, or password reset path.
- **FR-002**: `POST /v1/auth/login` MUST use one shared `ever-now-email-v1` grammar and canonical byte
  representation across Rust, web, tests, and OpenAPI: trim surrounding ASCII space/tab, reject
  control/non-ASCII input, require one unquoted dot-atom local part of 1–64 bytes, require an ASCII
  DNS-style domain whose labels are 1–63 bytes and do not start/end with `-`, cap the canonical
  address at 254 bytes and the raw trimmed-or-untrimmed input at 270 bytes, and lowercase local/domain
  for equality. Quoted locals, comments, address
  literals, Unicode/IDNA, and internal whitespace are rejected in this MVP. Provider `+`/dot alias
  folding remains forbidden until GATE-004. Before activation, existing account, live-token, and
  login-outbox addresses MUST be audited through the exact parser for rejected legacy forms and
  canonical collisions. No migration may silently rewrite, merge, or strand them; GATE-001/004 MUST
  approve a compatibility/remediation disposition while public responses remain account-neutral.
- **FR-003**: Below all budgets, known and unknown addresses MUST receive the same neutral public
  success status/body and comparable work path; the response MUST NOT reveal account existence.
- **FR-004**: One admitted request MUST atomically persist one hashed login token and one mail-outbox
  row in the same transaction; partial token, mail, or limiter commits are forbidden.
- **FR-005**: Admission MUST be atomic across processes for each normalized address. A configured
  limit of five MUST yield exactly five successes under the 32-request/two-pool barrier test.
- **FR-006**: Admission MUST first acquire the authoritative policy and deduplicated scope locks in stable
  order, then sample exactly one PostgreSQL `clock_timestamp()` scalar and reuse it for window/count,
  next-eligible instant, event/token creation, and token expiry in that transaction. A pre-lock
  `transaction_timestamp()`/statement timestamp is forbidden because it can become stale while waiting;
  application clock skew MUST NOT change the result. Time intervals are half-open: an admission event
  is active exactly when `admitted_at + policy_window > db_now`; equality is expired and cleanup-eligible.
  A token, session, request-binding grant, or intent is usable exactly when `db_now < expires_at` and its
  explicit terminal/revocation fields are absent; equality is invalid. Cleanup uses the complementary
  `expires_at <= db_now` predicate but still respects all retention/reference gates. Exact equality and
  ±1 microsecond are mandatory vectors across old/new policy overlap and every credential boundary.
- **FR-007**: Admission MUST combine per-address, trusted-client-source, and provider/global circuit
  protection. No untrusted forwarding header may become a source key without an explicit trusted
  proxy configuration. The socket peer plus GATE-006's one approved header grammar/trusted ranges
  MUST be resolved right-to-left; untrusted peers ignore forwarded data, while malformed/conflicting
  trusted-proxy chains or no trustworthy source return the existing neutral no-store 503
  `identity_unavailable` contract with no token/mail/quota write—never 422 or quota 429. Canonical
  source bytes MUST collapse IPv4-mapped IPv6 and apply GATE-006's approved IPv6 address/prefix length
  before hashing so equivalent spellings or attacker-rotated addresses cannot mint unintended budgets.
- **FR-008**: Multi-scope admission MUST have deterministic lock order and all-or-nothing counter
  consumption so cross-scope requests cannot deadlock or leak quota.
- **FR-009**: A refusal MUST write no token/mail and return a stable neutral error code, a
  DB-derived retry instant, and `Retry-After`; known and unknown addresses MUST share the contract.
  When multiple scopes refuse, the response MUST use the maximum next-eligible instant after all
  applicable scopes have been inspected in deterministic lock order. `retry_at` is the exact maximum
  active oldest-event-plus-window DB instant and integer `retry_after_seconds` plus HTTP `Retry-After`
  MUST both equal `max(1, ceil((retry_at - db_now) / 1 second))` from the same post-lock scalar; body and
  header divergence fails the contract.
- **FR-010**: The current five-per-15-minute address budget is an engineering default, not a ruling. Address/source/provider budgets MUST be explicit validated configuration and observable
  without exposing keys. One database-owned active-policy head MUST prevent mixed replica versions
  or keyed-digest rotation from creating disjoint fresh budgets. The head MUST persist the complete
  old and new address/source/provider limits/windows plus old/new digest-key ids, monotonic generations,
  and domain-separated key fingerprints during one transition. Admission-key ids are immutable within
  one installation namespace and generations never decrease or repeat. The issuer projection MUST contain
  exactly the active key while idle and exactly active plus previous while transitioning; a missing,
  extra, reused-id, wrong-generation, or fingerprint-mismatched key fails readiness before admission.
  Web, delivery, migration, support, and ordinary database roles MUST receive no admission-digest secret;
  every replica MUST derive the exact 32 raw-byte scope digest as
  `HMAC-SHA256(key, ASCII("ever-now-admission-scope-v1") || 0x00 || scope_kind_tag ||
  u16be(subject_length) || subject_bytes)`. Tags are provider `0x01`, source `0x02`, address `0x03`.
  Provider subject bytes are empty. Address subject bytes are the exact `ever-now-email-v1` canonical ASCII.
  Source subject bytes are `family_tag || u8(prefix_bits) || network_bytes`: IPv4 uses family `0x04`,
  prefix 32, and four bytes; IPv4-mapped IPv6 first becomes that form. IPv6 uses family `0x06`,
  GATE-006's validated 0..128 prefix, and 16 network-order bytes with every host bit zero. Any other
  length/tag/noncanonical host bits fail before lookup. The writer capability is specifically bound to
  serializer `ever-now-admission-scope-v1`; Rust/SQL fixtures and every overlapping old/new writer MUST pass
  one shared accepted/rejected/keyed-vector file so equal key+subject cannot create disjoint scope rows.
  a request MUST lock, evaluate, and record every applicable old/new scope and may pass only when both
  policies pass. The locked policy head—not scope-row metadata—is the sole limit/window source. Equal
  old/new digest identities MUST be deduplicated before locking/insertion: both policies evaluate the
  same event history under their own windows/limits, while one admitted request inserts exactly one
  `(scope_id,admission_id)` event per distinct scope. A digest-only transition evaluates and records
  both distinct keyed scope identities once. History MUST be retained through the maximum old/new window. A second policy or digest
  transition MUST be rejected until the first is retired, with tests for `A -> B -> attempted C` and
  `K1 -> K2 -> attempted K3`. The previous key may leave the issuer projection only after DB time is
  past `transition_until` and all retained event history that could require it is outside the configured
  horizon; attempted K3 projection before that fails rather than evicting K1. Initial legacy activation
  MUST enter a DB-owned `draining` mode that
  rejects every old and new issuance, wait the longest legacy/new admission window using DB time, then
  atomically enter `active`; a paused legacy insert MUST still fail the DB guard. Exact-cap claims begin
  only at the recorded active epoch, so activation cannot reset unmodeled recent traffic. The sole
  exception is a genuinely fresh official installation. A new global migration-session API MUST hold
  the existing session advisory lock across the ordered complete migration-set list and prove the user
  catalog empty before feature bootstrap DDL. Only then may it create the narrowly scoped runner-owned
  `installation_provenance` metadata plus nullable `ever_now_migrations.run_id` outside the registered chain
  and persist the single-use row before migration one. The later registered additive migration uses
  idempotent DDL and MUST fail unless the runner-created types, constraints, owner, and grants match
  exactly. On any existing or empty-looking upgrade database, pre-chain metadata DDL is forbidden until
  after the non-synthetic backup gate; the registered migration creates/validates it with null run ids
  and forces full drain. A lawful fresh row is bound to a 16-byte OS-CSPRNG run id encoded as exactly
  32 lowercase hex bytes, the local bootstrap installation-nonce digest, and the exact migration-chain
  digest. `ever-now-migration-chain-v1` is SHA-256 over `ASCII("ever-now-migration-chain-v1") || 0x00 ||
  u32be(set_count)` followed, in the runner's exact resolved set order, by each
  `u16be(schema_name_length) || schema_name_ascii || u32be(migration_count)` and then each migration in
  strictly ascending version order as `i64be(version) || u16be(name_length) || name_ascii ||
  checksum_raw8`. Schema/name are 1..255 bytes matching `[a-z0-9_]+`; checksum is exactly eight raw
  bytes decoded from the runner's canonical 16-lowercase-hex FNV-1a-64 checksum. Counts/lengths are
  bounded before allocation; duplicate schema/version, alternate order/case/hex, invalid UTF-8/ASCII,
  overflow, or trailing bytes fail. One versioned fixture MUST cover the empty/set/multi-set chain plus
  ambiguous concatenation, reorder, name/version/checksum substitution, and run-id encoding. Per-migration commits remain unchanged but their
  bookkeeping rows carry that run id. Only after the same locked session has applied the exact pristine
  chain and still proves zero identity/domain/admission/outbox data or writer capability/heartbeat/lease
  may finalization atomically consume the row to initialize the approved admission head `active`
  and credential-payload head `hpke_required` before any writer starts. Missing, ambiguous, replayed,
  separately inserted/forged, partial/crashed, data-bearing, or upgrade provenance MUST fail the shortcut and use the
  full drain/cutover; it can never reset an existing budget or plaintext-writer history.
- **FR-011**: Active admission work MUST be bounded by current-window scope/event state, not `COUNT`
  over all historical login tokens. Supporting indexes and bounded retention MUST be part of the feature.

#### Token verification and sessions

- **FR-012**: Login tokens MUST contain at least 256 bits from the OS CSPRNG. Credential-verification
  state MUST store only a cryptographic hash; the raw value may exist only in the protected delivery
  payload governed by FR-043. Each token MUST be single-purpose and accepted at most once by one
  atomic consuming write.
- **FR-013**: Unknown, malformed, expired, and already-consumed login tokens MUST share one public
  failure status/body and MUST NOT disclose which state occurred.
- **FR-014**: Successful verification for a canonical mailbox that already belongs to an eligible account
  MUST consume the token and mint one session atomically. Magic-link verification alone MUST NOT create
  an account for an unknown mailbox. A mailbox matching a pre-feature `legacy_unruled` account is a third,
  blocked class: it is neither eligible nor unknown and MUST NOT enter the paid continuation or duplicate-
  birth path. Target-posture readiness MUST remain false while any such account lacks an GATE-001 lawful
  disposition; a defense-in-depth encounter returns 503 with exact `Cache-Control: no-store`, leaves the token unconsumed, and
  mutates no account/proof/session/continuation/provider/domain/ledger state. A pure-login token for a truly
  unknown mailbox is not a paid-acquisition authority: deliberate verification consumes only that token,
  returns 202 private/no-store `{ "status": "account_required" }`, exposes a normal public-marketplace link,
  and creates no continuation/action intent/authority/provider/domain/ledger effect. A signed-out acquisition
  MUST instead atomically call Feature 007's typed creation port with exactly one frozen action intent before
  provider I/O or mail delivery. Feature 007 owns the single active `(canonical_email,payment_signup)`
  continuation, token/action-intent links, transition functions and writer grants; Features 009/010/012 have
  no direct writer. Verification of its acquisition-linked token leaves the token live/unconsumed, creates no
  session/account/domain/ledger/provider effect in Feature 007, and returns 202 with exact
  `Cache-Control: no-store` body `{ "status": "continue_payment" }`. The continuation starts at the first linked token's DB expiry and a
  later-expiring live token atomically extends it to the greatest linked expiry; an identical retry or any
  distinct still-live token for that mailbox returns the same 202 and creates no second continuation.
  Each linked action intent has immutable DB `created_at` and
  `expires_at=least(created_at+identity_continuation_action_intent_ttl_seconds, continuation_expires_at_at_link)`;
  equality is expired and later token linkage never extends it. Its owner exposes only `unexecuted`,
  `provider_started_or_ambiguous`, `provider_terminal_unapplied`, `applied`, `cancelled`, or `expired` to
  this feature. It cannot expire or cancel while leaving a linked token live: expiry occurs only at/after the greatest
  linked expiry, while cancel atomically revokes all linked unconsumed tokens and cancels only unexecuted intents.
  A `provider_started_or_ambiguous` or `provider_terminal_unapplied` intent keeps the continuation nonterminal
  until authoritative reconciliation and idempotent application or compensation; no timeout or operator
  assertion may guess that the provider did nothing.
  When and only when the verifying token's immutable continuation link names an action intent, the 202 web
  response MUST replace the verification intent with a purpose/path-separated
  `ever-now-continuation-authority-v1` HttpOnly envelope containing that same raw login token; no new bearer or
  plaintext token persistence is permitted. The token link MUST snapshot the non-null action-intent id,
  token/continuation/action-intent/binding expiries, active signed-policy id/generation/digest, signed
  resume-capability TTL, and immutable `resume_authority_expires_at` at link time. That expiry is exact checked
  `least(linked_at + resume_capability_ttl_seconds_at_link, linked_token_expires_at,
  continuation_expires_at_at_link, action_intent_expires_at_at_link, request_binding_expires_at)` in same-browser
  mode and omits the final term in cross-device mode; equality is dead and later token/continuation extension
  or policy rotation MUST NOT extend it. Pure login has no continuation linkage and issues no resume authority. The
  verification action MUST conditionally return only the canonical DB expiry to its server-side web caller as
  `X-Ever-Now-Continuation-Expires-At-Unix-Us`; presence means that exact non-null mapping and absence means null
  intent. The web server MUST strip the handoff header, retain the exact 202 body, seal the token it already
  opened from the verification intent, and derive only a conservative cookie `Max-Age`; no application-clock
  expiry, caller boolean, browser id, or alternate bearer is permitted.
  Deployed HTTPS uses `__Host-ever_now_continue; Secure; HttpOnly; SameSite=Lax; Path=/`; exact official
  loopback HTTP uses `ever_now_continue; HttpOnly; SameSite=Lax; Path=/login/continue`. Middleware MUST accept
  it only for scanner-safe status `GET /login/continue` and exact empty-form same-origin/CSRF-protected
  resume `POST /login/continue`. A pure-login `account_required` response sets neither cookie nor handoff
  header and cannot call these routes. The web server opens an acquisition cookie and calls only the private-listener
  `POST /v1/auth/continuation/status` or `POST /v1/auth/continuation/resume` with the raw token and, in
  same-browser mode, the current authenticated request-binding grant. The API MUST hash/resolve the live
  token, lock/revalidate its immutable continuation/action-intent/binding/expiry mapping, and accept no
  browser-supplied e-mail, account, continuation, action-intent, provider, agent, or operator id. Private-
  caller authentication authorizes transport only and MUST NOT substitute for the mailbox bearer.
  Status is non-mutating/replayable. Resume addresses only the same immutable action intent. Current Feature
  010 T075 is session/actor scoped and MUST NOT be used. Launch is blocked until Feature 010 owns and
  publishes `F010-IDENTITY-CONTINUATION-PORT-v1`: a private typed Rust interface with exactly
  `getIdentityBoundActionStatus` and `resumeIdentityBoundAction`. Its request is exactly
  `feature007_authority_resolution_id`, `authority_binding_sha256`, and `authority_expires_at`; Feature 010
  locks/re-reads the immutable mapping/payment truth and alone derives
  `(identity_continuation_id, action_intent_id, action_id, contract_version, internally_derived_key)`.
  It accepts no public operation id, token, binding grant, e-mail, account, actor override, legal payload,
  or caller idempotency key. Feature 007 MUST NOT create a second payment state machine or another provider
  operation. The port returns only `unavailable|pending|completed|action_required`; Feature 007 maps these
  to its coarse browser projection without exposing a raw intent/provider id or provider payload. No raw intent/
  provider id or provider payload enters a URL/HTML/browser JSON response. Missing, malformed, unknown,
  expired, revoked, binding-mismatched, or unlinked authority MUST render the same private/no-store
  `unavailable` web state and clear the continuation cookie without account/session/provider mutation.
  Settlement preserves live tokens so ordinary post-account verification can consume exactly one; terminal
  PII cleanup follows GATE-005 and cannot detach a live token or enable an early second active row. Each
  individual DB-token expiry/cancellation makes that token the ordinary neutral 401. If a live session belongs to a different
  account, verification MUST return a stable account-neutral switch-required response without
  consuming the token or replacing the cookie. That check occurs before any paid continuation; a live account A
  plus a valid previously-unknown mailbox-B token returning 409 MUST leave account, creation-proof,
  token, session, outbox, and domain counts unchanged. A same-account verification MUST atomically consume
  the link, revoke the presented old session,
  mint a new session for that same account, and replace the cookie. After a different-account refusal,
  the sealed intent remains usable only through an explicit sign-out-then-confirm sequence whose
  logout received confirmed idempotent DB revocation. A logout 503 clears the verification-intent
  cookie but retains the exact posture-specific host-only HttpOnly session bearer so that DB revocation can be
  retried; it leaves the login token unconsumed and cannot continue the switch. A
  token-bearing GET/prefetch MUST never call this consuming operation; only a deliberate same-origin
  POST from the clean confirmation flow may. Before that POST, the no-store clean page MUST display
  the canonical target mailbox and offer explicit continue/cancel. The web server MUST obtain that
  mailbox through the non-consuming `POST /v1/auth/inspect` API operation: after the unavoidable
  token-bearing e-mail URL reaches the redacted server landing, the raw token may transit only in
  server-to-API JSON bodies for inspect/re-inspect and the explicit consuming verify operation, never
  a subsequent URL/path/header/browser-JavaScript/log/artifact; live unconsumed tokens return a private/no-store
  mailbox plus DB-owned inspection/expiry instants, all malformed/unknown/expired/consumed states share the neutral link-invalid
  response, and inspection changes no token/account/session/mail row.
  The binding-grant response and inspection response serialize these DB instants only as canonical
  unsigned decimal Unix-microsecond strings (`binding_expires_at_unix_us`, `inspected_at_unix_us`,
  `token_expires_at_unix_us`) in range 0..253402300799999999. Rust and Node MUST parse ASCII directly to
  integer/BigInt without JavaScript `Date`/`Number`, rounding, offsets, fractions, exponents, sign, or
  leading zero except the single value `0`; equality and +/-1 microsecond shared vectors bind the response, decoded grant, DB value,
  and authenticated intent header byte-for-byte.
  If GATE-002 selects same-browser
  binding, issuance MUST use a prior no-JavaScript browser round trip. When no live request cookie is
  present, the web server calls the web-server-only non-mutating `POST /v1/auth/binding-grant`; the API
  samples PostgreSQL `clock_timestamp()`, mints 32 OS-CSPRNG nonce bytes, and returns one private/no-store
  opaque authenticated grant without writing a DB row, token, or mail. The grant is base64url without
  padding over `0x01 || u8(key_id_length) || key_id_utf8 ||
  i64be(binding_expires_at_unix_microseconds) || nonce32 || origin_posture_byte ||
  u16be(origin_length) || canonical_web_origin_ascii || mac32`, where `mac32` is
  `HMAC-SHA256(key, ASCII("ever-now-login-request-binding-v1") || 0x00 || every preceding decoded grant
  byte)`. Key ids and canonical origin/posture follow the intent rules; one active grant-MAC key plus
  an immutable-id retained set remains until every grant it signed has passed GATE-005's maximum TTL.
  Because the shortest valid canonical origin is deployed HTTPS `https://a` (9 ASCII bytes), the
  shortest decoded grant is 87 bytes and its canonical unpadded base64url form is exactly 116
  characters; the maximum is 1407. Inputs of 106..115 characters, as well as any other out-of-bound or
  noncanonical encoding, MUST be rejected before authentication or lookup.
  `POST /v1/auth/binding-grant` and `POST /v1/auth/inspect` MUST be registered only on a dedicated
  internal application listener absent from the public proxy/router; an external request receives 404
  without forwarding. Both additionally require exactly one `x-ever-now-private-web-caller` value in the
  canonical form `v1.<key-id>.<secret>`, where key id matches `[A-Za-z0-9_-]{1,64}` and
  secret is 43 base64url-without-padding ASCII bytes decoding to 32 OS-CSPRNG bytes. Missing, duplicate/
  folded, malformed, unknown, retired, or wrong credentials share one private/no-store 403 before body
  parsing, token lookup, grant minting, or any mutation. The dedicated read-only credential projection is
  mounted only into the API and web-server workloads, never reaches a browser/env/log, and uses one active
  plus one previous id: API accepts the new key before the web switches, previous retires only after the
  maximum in-flight request bound and zero-old-use evidence, and no id/secret is reused.
  The web stores the exact opaque grant in a host-only `HttpOnly`, `SameSite=Lax` cookie and returns a
  303 to the clean login form. Deployed HTTPS names it `__Host-ever_now_login_request` with `Secure; Path=/`;
  exact official loopback HTTP uses `ever_now_login_request` with `Path=/login`. A later request forwards
  that exact grant server-to-server. Admission authenticates/canonical-parses it, requires DB time before
  its absolute expiry, derives `request_binding_hash=SHA-256(nonce32)`, and sets token expiry to exactly
  `min(db_now + configured_link_ttl, binding_expires_at)` using its one post-lock `db_now`; a nonpositive/
  insufficient useful interval refuses without quota/token/mail writes. The GATE-005 binding TTL may
  outlive one link because the grant alone cannot authenticate a login. The same transaction persists
  only the derived hash on `login_token`. Inspect and consume MUST authenticate the forwarded current
  grant and constant-time match its derived hash with the stored hash; absence,
  malformed nonce, or a different browser returns the neutral link-invalid response, creates no intent,
  and mutates nothing. The intent's clear authenticated binding field MUST equal that stored/current
  hash. GATE-002 MUST also select one exact multiple-request lifecycle. Both safe branches keep the
  already-echoed grant/nonce/hash/absolute expiry fixed for the binding epoch; neither rotates or extends
  it in the token-issuing response.
  In `reuse-live-binding`, later admitted requests from that browser reuse the current live nonce/hash;
  reverse-ordered delivery leaves
  both links valid until the first successful consume atomically supersedes every live token and pending
  credential mail sharing that binding, including a different address requested by the same browser, then
  clears the request cookie, so every losing link is neutral-invalid and cannot rotate/mint again. Cancel
  or one invalid/transient link retains the cookie until its bounded expiry. In
  `newest-request-wins`, each new admission uses the same echoed binding and atomically supersedes every
  earlier live token plus not-yet-provider-started credential mail sharing it across addresses before
  writing the new token/mail. No prior-binding input or cookie rotation exists, so an unrelated browser's
  links cannot be targeted. Already-sent/provider-started older delivery is reconciled under its existing
  attempt state but its token is neutral-invalid. The request cookie survives cancel/old-link/transient
  failure and clears only on a successful consume or DB-confirmed terminal expiry. A malformed or
  duplicated request cookie is cleared and receives a generic no-store restart response before API
  issuance, with no token/mail/account/session mutation. Network loss before API commit changes nothing;
  loss after commit still leaves the browser holding the binding needed by the mailed token. Both branches
  require first-cookie-round-trip, lost-before/after-commit, same-address and A-then-B-address reverse-
  delivery, and two-browser attacker
  Rust/provider/browser controls and no token/mail/session/domain mutation from the losing link beyond the
  selected atomic supersession transition. If GATE-002 selects cross-device confirmation, issuance/inspect/verify binding fields MUST be
  absent, the DB field null, the intent field all-zero, and the informed target-mailbox confirmation
  remains mandatory. Cookie/nonce/hash values MUST never be logged. Any post-login
  `next` value MUST resolve only to a normalized same-origin application path. Absolute,
  protocol-relative, backslash/control-character, credential-bearing, or ambiguous/double-encoded
  values MUST resolve to the fixed `/dashboard` fallback and MUST never influence an external origin.
  When two distinct live tokens for one previously unknown canonical mailbox race in cross-device mode,
  verification MUST serialize on a domain-separated canonical-mailbox key before token/account locks and
  recheck all state. If no account exists, neither verifier may create one or mint a session: at most one
  bounded mailbox-controlled payment-signup continuation may be recorded and both public outcomes remain
  account-neutral, with no partial token/account/proof/session/domain/ledger/provider mutation. If a
  payment-created account already exists, ordinary single-use verification/session rules apply.
  Every same-browser admission or consume MUST first acquire one transaction advisory lock derived as
  the signed big-endian i64 in the first eight bytes of
  `SHA-256(ASCII("ever-now-request-binding-lock-v1") || 0x00 || request_binding_hash_raw32)` before any
  shared verification/delivery lock. Under it, the transaction follows the complete same-browser order:
  affected token hashes, outbox ids, attempt ids, canonical mailbox bytes, linked action-intent ids,
  session hashes, account ULID
  bytes, then domain primary keys, ascending within each class. It rechecks expiry/terminal/provider state
  only after every required wait and then inserts newest/successfully consumes one and supersedes the rest.
  Cross-device instead begins with canonical mailbox and then uses token→outbox→attempt→action-intent→
  session→account→domain. Hash collision may only over-serialize. For an existing eligible account, two same-binding links
  confirmed concurrently produce one successful consume/session and one neutral loser. For an unknown
  mailbox they produce no account/proof/session/domain/ledger/provider effect and at most one bounded paid-
  signup continuation. Neither branch deadlocks or lets a transaction lock its own token first.
  - **Note (D105)**: D105 makes the assistant sign-in only
    and rests on its item 2, "a free sign-in link is enough"; its binding constraint 1 names this
    requirement. "Magic-link verification alone MUST NOT create an account for an unknown mailbox" is
    SPEC's reading of the payment-creates-the-account ruling,
    whose words say an account is created after payment and do not say a sign-in link may not create one.
    `verify_login` (`crates/auth/src/lib.rs`) creates the account on first login, so
    building FR-014 as written would reverse D105 without anyone deciding to reverse it. Whether a sign-in
    link may create an account is **OPEN — an open question, not an implementer's choice**. D105 binding constraint 1 says how accounts are created must be ruled on
    "before FR-014 is built", so **FR-014 as a whole is neither built nor accepted until it is decided**,
    and no clause of it may be built first as a default. Every clause that rests on
    the reading itself, each leaving an unknown mailbox without an account, is:
    - "Magic-link verification alone MUST NOT create an account for an unknown mailbox";
    - the pure-login branch: a token for a truly unknown mailbox "is not a paid-acquisition authority", is
      consumed and returns `{ "status": "account_required" }` with no continuation, and that response
      "sets neither cookie nor handoff header";
    - the acquisition-linked branch: verifying a token that a signed-out acquisition linked through
      Feature 007's typed creation port "creates no session/account/domain/ledger/provider effect" and
      returns `{ "status": "continue_payment" }`, and "Settlement preserves live tokens so ordinary
      post-account verification can consume exactly one"; with that branch go the continuation-authority
      envelope and cookie, the handoff header, the `/login/continue` routes and the private status and
      resume calls, which FR-014 issues "When and only when" a token is linked to an action intent;
    - the `legacy_unruled` class, defined as "neither eligible nor unknown" and barred from "the paid
      continuation or duplicate-birth path", which presumes an unknown mailbox reaches an account only
      through payment;
    - the cross-device race: "If no account exists, neither verifier may create one or mint a session",
      with at most one "payment-signup continuation", and "If a payment-created account already exists";
    - the same-binding race: "For an unknown mailbox they produce no account/proof/session/domain/ledger/
      provider effect and at most one bounded paid-signup continuation".

    The rest of FR-014 (existing-account consume and its race, same-account rotation, different-account
    switch refusal, whose "before any paid continuation" refers to the acquisition-linked branch above,
    sign-out-then-confirm, inspect, the request-binding grant and its lifecycle, lock order and `next`
    handling) does not state the reading, but it is part of FR-014 and waits with it. Until it is decided, D105's "a free sign-in link is enough" must stay true: nothing built from this package may
    stop `verify_login` creating the account on first login (binding constraint 1: "Feature 007 must not
    quietly break" it). Every task that builds or proves FR-014 behaviour carries a D105 note naming its
    FR-014 parts; the FR-014 row of the checklist's Requirements-to-Tasks Trace lists them, including the
    tasks that build FR-014 behaviour without being traced to it.
- **FR-015**: Session tokens MUST contain at least 256 bits from the OS CSPRNG, be stored only as a
  hash, and expose the raw value only in the one successful client/cookie response.
- **FR-016**: Browser sessions MUST use a host-only `HttpOnly`, `SameSite=Lax`, `Path=/` cookie with
  matching expiry. Deployed HTTPS uses the cookie name `__Host-ever_now_session` and the required `Secure`
  attribute, so a sibling subdomain cannot inject a session cookie; only the exact official loopback-HTTP
  compose posture uses the unprefixed logical name `ever_now_session` without `Secure`.
- **FR-017**: The web server MUST forward the cookie server-to-server; browser JavaScript MUST NOT
  read or copy it. Before forwarding, the web edge MUST inspect the raw inbound physical
  `Authorization`, `x-ever-now-session`, and `Cookie` fields using FR-018's multiplicity rules. A browser
  request that presents the posture session cookie together with either credential header, presents
  both credential headers, or presents any duplicate/folded target cookie/header shape MUST return
  400 `credential_ambiguous` before body parsing, credential lookup, proxy rewriting, or forwarding.
  The edge MUST NOT choose, merge, strip, or overwrite one credential to make the request acceptable;
  the failure is `private, no-store` and causes no API/domain mutation. Public API callers without a
  browser session cookie may use the documented bearer/header credential shapes.
- **FR-018**: Credential parsing MUST inspect raw header field instances before a framework/proxy can
  choose first/last or comma-join them. Exactly zero or one `Authorization` field and zero or one
  `x-ever-now-session` field are permitted. Duplicate equal/different instances, comma-list/folded values,
  or both shapes MUST return the same 400 `credential_ambiguous` contract before lookup and select no
  principal. One `Authorization` value accepts only an ASCII-case-insensitive `Bearer` scheme, one SP,
  and one 64-lowercase-hex session token with no leading/trailing whitespace; one `x-ever-now-session` value
  is exactly that token. Any single presented malformed/noncanonical shape returns the ordinary 401 and
  never demotes to guest. The web MUST likewise parse all raw `Cookie` field lines before its cookie
  library: duplicate instances of the posture's session, login-request, or login-intent name—including
  equal values and values split/folded across lines—return 400. The deployed names are
  `__Host-ever_now_session`, `__Host-ever_now_login_request`, and `__Host-ever_now_login_intent`; exact official
  loopback HTTP uses `ever_now_session`, `ever_now_login_request`, and `ever_now_login_intent`. Such ambiguity MUST
  clear the affected host-only cookies, and cause no forwarding, consume, account, token, session, or
  domain mutation. A single malformed target cookie follows its route's neutral/401 failure; it never
  supplies a principal. Cookie-order and sibling-domain cookie-toss permutations are mandatory controls.
- **FR-019**: Unknown, expired, and revoked sessions MUST resolve identically. A presented dead
  credential MUST NEVER demote to guest for a protected read/write in any posture. The public
  verification flow is the explicit credential-establishment exception: exactly one syntactically canonical
  but unknown/expired/revoked optional credential in any one otherwise permitted cookie, bearer, or
  `x-ever-now-session` shape supplies no principal, while a separately valid confirmed link may mint the new
  session. The browser flow clears a dead cookie; direct API credential headers have no cookie to clear.
  Malformed or ambiguous optional credentials do not use this exception and return the ordinary 401/400.
- **FR-020**: Successful logout means the API confirmed idempotent database revocation and the web
  response cleared the browser session cookie. If the revocation call fails/returns 503, the web
  response MUST retain the exact posture-specific host-only HttpOnly session cookie needed to retry that database
  revocation, MUST report logout unconfirmed rather than success, clear any preserved verification
  intent, and MUST NOT consume a pending login token or mint/switch to another account. The retry MUST
  present that same cookie; only confirmed revocation clears it, and a failed attempt MUST NOT turn into
  false missing-session success through local deletion. Repeated already-dead/missing-session logout
  remains a confirmed idempotent success when the API confirms that state.
  Logout with no credential or one canonical but unknown/expired/revoked credential therefore returns
  that same confirmed 200; exactly one physically well-delimited but malformed/noncanonical credential
  returns 401 `invalid_logout_credential`, while multiple shapes/instances remain 400
  `credential_ambiguous`, all with no principal selection or domain mutation.
- **FR-021**: Session and verification MUST acquire their stable-order security locks first, then sample
  and reuse one PostgreSQL `clock_timestamp()` scalar for validity/consume/revoke/session timestamps;
  pre-lock transaction/statement time is forbidden. Thus
  replica/application clock differences MUST NOT extend a credential. For every protected money or
  ownership mutation, live-session validation and the domain write MUST share one database
  transaction/linearization point with revocation/expiry, so no prechecked principal escapes into a
  later write.
- **FR-022**: The 15-minute login and 30-day session TTLs remain explicit engineering defaults
  pending GATE-005; code, cookie, docs, and tests MUST share one configured value per TTL.

#### Account and handle identity

- **FR-023**: An account MUST have one stable opaque id and one normalized proven e-mail; account
  creation timing MUST follow GATE-001 and MUST be transactionally tied to its qualifying proof.
  The proof MUST be a durable minimal non-credential `AccountCreationProof` retained independently
  for the account lifetime; expiring login-token cleanup MUST NOT delete or invalidate it.
  A non-null/free-form evidence string is not proof. Runtime roles MUST have no direct write to account/
  proof reciprocal fields; one owner-owned hardened function MUST validate kind-specific evidence in
  the same transaction: one Feature 010 operation with `kind=capture`; one immutable authenticated provider
  observation that advanced `provider_outcome_state=succeeded`; `application_state=pending`; and reciprocal
  operation/subject/amount/currency/entity/accountable-principal/funding-principal/Feature-012 receipt/
  legal-package/action-fingerprint correlations through real FKs, or an immutable typed legacy-
  grandfathering decision matching account/kind. The post-success transaction advances
  `application_state pending->applied` atomically with account/proof/domain/ledger/outbox. Setup, onboarding,
  authorization, action-required, pending, ambiguous, simulated, caller-asserted and crossed evidence is
  structurally ineligible.
  `verified_login` remains a non-activatable historical parser/inventory value and every target birth
  writer rejects it. An exact kind CHECK selects one evidence branch.
  Release evidence MUST include Feature 012's protected real-rail qualifying-capture lane with fail-on-
  missing/skipped/pending credentials/results and an existing-mailbox no-charge control. Synthetic/fake
  settlement proves local transitions only and cannot qualify launch account birth.
  Missing/fake/unsettled/expired/cross-account/cross-mailbox/cross-kind/cross-operation evidence MUST roll back both rows.
  Pre-feature accounts MUST enter an explicit `legacy_unruled` proof state—not an invented payment or
  login proof—and their session/handle/launch eligibility remains GATE-001-gated until disposition.
  - **Note (D105)**: the target proof kinds (a qualifying capture or a legacy grandfathering
    decision, and nothing else) and "`verified_login` remains a non-activatable historical parser/inventory
    value and every target birth writer rejects it" rest on the reading D105 binding constraint 1 flags:
    that payment is the only way a new account is born. The ruling's words say
    an account is created after payment and do not say a sign-in link may not create one, and on `develop`
    today `verify_login` (`crates/auth/src/lib.rs`) creates the account on first login. Whether a sign-in
    link may create an account is **OPEN**, so neither the capture-only proof rule nor the
    rejection of `verified_login` is built until it is decided; see the D105 note beside FR-014.
- **FR-024**: A live eligible account MAY claim at most one handle, and a handle MAY belong to at
  most one account; database constraints MUST settle both races. Any ruled qualified/soft-hold/
  grandfathered allocation MUST have a typed `HandleAllocationProof` whose account+kind+handle composite
  FK matches the account and whose exact GATE-007-selected real payment/hold/decision source is locked
  and valid. Runtime direct account/proof writes are revoked; only an owner-owned hardened allocation
  function may atomically validate evidence and set the reciprocal fields. Arbitrary strings and
  missing/fake/expired/cancelled/cross-account/cross-handle/cross-kind sources MUST fail without a handle.
- **FR-025**: Handles MUST follow GATE-007's final start/end/character/length grammar, honor one
  canonical reserved registry including all one- and two-character names, and never be silently
  rotated or transferred. Rust and web copies MUST be generated from or checked against one source.
  Every actual or planned root static/application route MUST be in that registry before handle
  resolution; the Rust validator, Solid source, and production `serve.mjs` resolver MUST match.
  Existing free claims MUST be inventoried as `legacy_unruled`; no payment/soft-hold qualification may
  be inferred and no legacy handle may be revoked/transferred/treated as paid before GATE-007 rules.
  Until GATE-007 fixes each typed evidence source/FK/status/expiry rule, that allocation branch cannot
  activate and no checklist/non-null reference may claim it is proven.
- **FR-026**: Protected ownership actions MUST derive account/handle from the live session and MUST
  ignore or reject conflicting identity fields in request bodies.
- **FR-027**: `GET /v1/me`, `GET /v1/my/overview`, `PUT /v1/my/profile`, and `GET /v1/my/wallet`
  MUST disclose or mutate only the live session's identity/data and return 401 for missing/dead
  sessions without cross-account information. Private success and error bodies MUST be the exact
  JSON shapes in `contracts/openapi.yaml`: profile/wallet without a claimed handle return
  `handle_required`, invalid or unknown/bounds-violating profile fields return `profile_invalid`,
  and every response is `private, no-store`; raw-string errors and silently accepted unknown fields
  are forbidden.

#### Launch posture and browser proof

- **FR-028**: `EVER_NOW_REQUIRE_AUTH` MUST be read once at boot with exact accepted bytes `0` or `1` only,
  surfaced in non-secret diagnostics, and tested as two named postures rather than mutated through
  process-global state inside one test. Empty, whitespace, case variants, `true`/`false`, `01`, and every
  other value fail readiness. Every deployed/public posture MUST set it explicitly; production activation
  requires `1` plus agreement with the closed database guest gate and activation epoch, never a silent
  default. Only exact official local compose may deliberately default absent to diagnosed compatibility
  `0`; an explicit invalid value still fails there.
- **FR-029**: Launch posture MUST refuse direct credential-free/body-identity money effects. For
  non-staff listing writes, time bids, rank claims, and buyer slot confirmation acquisition,
  a signed-out caller instead receives one account-existence-neutral 202 continuation and may create
  only one bounded immutable action intent plus mailbox continuation. The intent uses FR-014's signed
  DB expiry and exact execution classes. Cancel/expiry affects only `unexecuted`;
  `provider_started_or_ambiguous` or `provider_terminal_unapplied` work keeps the continuation nonterminal until authoritative reconcile plus apply/
  compensate, so target routes cannot abandon or duplicate an external effect. It makes no direct synchronous
  notification-provider call; only the single bounded continuation outbox/delivery is permitted, with no
  payment-provider checkout/charge, direct domain, or ledger effect. Admission exhaustion on every such
  signed-out route returns the same neutral 429 body, integer DB-derived `Retry-After`, and
  `Cache-Control: private, no-store` for known/new mailboxes with zero mutation. Presented malformed/dead
  credentials return 401 and never demote into that continuation. Every non-null intent MUST be viewed/
  resumed only through FR-014's mailbox-owned authority and the still-blocking Feature-010-owned
  `F010-IDENTITY-CONTINUATION-PORT-v1`; a money route MUST NOT introduce an alternate status bearer, browser
  intent/provider selector, operator substitution, or second provider state machine. Target
  `identity-write-route-inventory-v2-slot-refuse-v1` makes post-purchase
  `POST /v1/slots/{id}/dispute` / `refusePurchasedTime` expressly not a signed-out acquisition: it MUST
  return 401 without mutation unless a live session account equals the persisted slot buyer. A body buyer,
  raw login token, verification intent, or FR-014 continuation authority supplies no route principal and
  MUST NOT create an action intent, freeze the slot, or change ledger/outbox state. A centralized machine-checked route/action inventory
  MUST default every new identity-bearing mutation to closed until its signed-out/auth/staff policy and
  bounded-effect tests are declared. The same atomic generation declares seller
  `POST /v1/slots/{id}/appeals` / `contestAutoRefund`, capability-only
  `POST /v1/slots/{id}/appeals/{appeal_id}/decisions` / `decideSellerRefundAppeal`, and legacy
  `POST /v1/slots/{id}/resolve` / `resolveSlotLegacyDisabled` as a private/no-store 410-only zero-write
  tombstone. The immutable `identity-write-route-inventory-v1-preserve-200-incompatible` baseline remains
  only for drift evidence; a mixed v1/v2 assembled router fails startup and CI.
- **FR-030**: Launch posture MUST preserve anonymous public reads, login request/verification, and
  the no-walled-garden profile/link surfaces.
- **FR-031**: A signed-in positive path MUST remain for each protected buyer/seller action. Routes
  without a real authorization model MUST remain closed; the v2 staff appeal decision requires its exact
  versioned capability and legacy `/resolve` never executes for any principal.
- **FR-032**: Compatibility and launch Playwright lanes MUST use separate databases and explicit
  actor fixtures. Helpers MUST NOT auto-login implicitly or skip negative controls. Each posture MUST
  compare the executed JSON report—not Playwright enumeration—to its own reviewed, version-controlled
  expected-ID and actor manifest plus digest generated from the exact candidate. A count of spec files and
  static test declarations is not the executable-instance baseline, because parameterized cases expand at
  collection. The compatibility
  and launch manifests define their exact reviewed instance sets, and launch includes every applicable
  compatibility ID plus reviewed auth-only tests. Any
  addition/removal requires an explicit baseline diff review. Every expected instance MUST have exactly
  one terminal passed result with retries zero; zero-result/listed-only, skipped/fixme/interrupted/
  unexpected/flaky outcomes, root/report errors, missing/extra IDs, or wrong aggregate count fail.
  Loop-defined tests sharing a source line MUST remain distinct by stable full identity. Parser controls
  MUST read cardinality `N` from the immutable reviewed manifest and prove `N/N` passes, `N-1/N` fails,
  listed-with-zero-results fails, skipped fails, same-cardinality actor mutation fails, and same-source
  loop instances do not collapse. No source constant may substitute for manifest cardinality.
- **FR-033**: Every launch refusal MUST assert the HTTP contract and absence of mutation relevant to
  that refusal. Every signed-out 202 path MUST separately prove identical existing/new status, body,
  and timing; at most one bounded immutable intent plus notification mailbox continuation; and zero
  payment-provider checkout/charge, ledger, listing, bid, claim, or slot effect.
- **FR-034**: Every signed-out continuation or refusal assertion MUST have the equivalent known-good
  compatibility request or an independently authenticated positive control, per Constitution VII.
- **FR-035**: Production activation MUST audit guest-created money/slot state and satisfy GATE-003
  before enabling the launch posture; absence of production today is evidence, not a migration rule.
  Before that audit, every guest-derived writer MUST report a guest-gate capability and participate in
  a database-linearized close. The inventory MUST include HTTP/API handlers plus timer, auction-close,
  settlement, retry, and outbox/background consumers whose work or lease can derive a money/slot effect
  from a guest action. The close epoch and audit snapshot MUST make a racing write/effect either
  pre-cutover and included or post-cutover and refused. Activation MUST pause acquisition by every such
  background capability, wait until every pre-epoch derivation/lease is terminal or durably classified
  and included, and enforce a close-versus-effect barrier in the same transaction as the final domain
  write; merely draining HTTP requests or observing an empty queue is insufficient. A worker paused
  after acquiring work but before effect MUST be unable to commit after the epoch unless that effect is
  included in the audited pre-epoch set. An audit while compatible writers, leases, prepared work, or
  unclassified derivations remain open is invalid evidence.
  The audit MUST include every guest-owned resource in the route inventory, including listings and
  profile/seller ownership as well as bids, rounds/winners, rank claims, slots, ledger, and outbox effects.

#### Development, retention, and observability

- **FR-036**: `EVER_NOW_DEV_MAIL=1` MAY expose raw development tokens only on an explicit loopback-bound
  local/test process. A non-loopback bind or deployed environment MUST fail closed.
- **FR-037**: Raw login/session tokens, opaque request-binding grants, sealed web-intent envelopes,
  private-web-caller credentials, and
  full e-mail addresses MUST NOT appear in Ever Now-controlled
  logs, traces, metrics, panic text, CI output, screenshots, test artifacts, or approved ordinary
  database views. The only external-processor copies are those explicitly classified and bounded by
  FR-043/GATE-005; Ever Now telemetry/evidence MUST never import them. The token-bearing
  web landing MUST set `Referrer-Policy: no-referrer` and `no-store`, load no third-party resource,
  redact the entire credential query from proxy/application access logs, seal only a short-lived
  encrypted/authenticated HttpOnly `SameSite=Lax` intent. Deployed HTTPS uses
  `__Host-ever_now_login_intent; Secure; Path=/` as the prefix requires; exact loopback HTTP uses
  `ever_now_login_intent; Path=/login/verify`. In both postures server middleware accepts/uses it only on
  the clean confirmation routes and never as a principal elsewhere. The landing MUST
  immediately redirect to a clean URL with no token-bearing history entry. The confirmation HTML
  MUST contain no raw token, and only an explicit CSRF-protected same-origin POST may unseal/consume it.
  The post-request “check your e-mail” route MUST NOT carry the address in its URL/query, history,
  referrer, or access log; it MUST use generic copy or a masked value from short-lived HttpOnly,
  private/no-store server state rather than `/login/check?to=<full-email>`.
  Every qualifying harness MUST maintain a never-printed in-memory secret registry containing every
  raw login bearer, raw session bearer, opaque request-binding grant, sealed web-intent envelope,
  sealed continuation-authority envelope,
  private-web-caller credential, and
  full synthetic recipient it actually issues or observes in
  that run, including retries/superseded credentials, and MUST feed the exact registry values to the
  release scanner before upload cleanup. Separate generated canaries MUST self-test each scanner class
  and context; they do not substitute for scanning the run's actual values. The scanner MUST search
  those exact bytes plus token-bearing URL/query/header/JSON/cookie contexts rather than infer secrecy
  from the shared 64-lowercase-hex shape. Its isolated fixture MUST place legitimate SHA-256 values in
  explicitly named, schema-qualified hash fields beside leaked raw values and prove both detection of
  every raw canary and no false positive only for those named hash fields; a blanket 64-hex allowlist is
  forbidden. One control MUST leak a non-canary bearer generated by the qualifying run in an unlabeled
  context and make the real evidence scan fail. Because CI console logs upload immediately, every
  secret-bearing API/web/worker/browser/provider child MUST run under a local wrapper that suppresses
  stdout/stderr from the remote job console, scans those captured streams first, and emits only a
  credential-free class/count summary. A control that writes the generated non-canary bearer to child
  stdout and stderr MUST prove it reaches neither console nor artifact upload. Registry values, offending bytes, and contaminated
  files MUST never be printed, persisted in uploaded evidence, or uploaded. Database proof MUST
  separately assert restricted columns/views/privileges and raw-value absence while permitting only
  the named hash fields.
  Deployed mode MUST fail boot without an independent high-entropy intent-sealing key ring. The exact
  `ever-now-web-intent-aes256gcm-v1` envelope MUST use Node Web Crypto `SubtleCrypto` AES-256-GCM, a fresh
  12-byte OS-CSPRNG nonce, a 16-byte tag, and base64url-without-padding encoding of
  `0x01 || u8(key_id_length) || key_id_utf8 || nonce12 || i64be(expires_at_unix_microseconds) ||
  request_nonce_sha256 || ciphertext_and_tag`; key ids MUST be 1..64 printable ASCII bytes. The
  token-bearing GET MUST first call the non-mutating inspect action server-side. With the full
  inspect round trip conservatively rounded up, the absolute envelope expiry MUST be exactly
  `min(inspected_at + configured_intent_max, token_expires_at - ceil(full_round_trip))`, using only
  PostgreSQL-owned instants; it MUST NOT be `application_now + duration` and MUST be rejected when
  not later than `inspected_at`. A conservative cookie `Max-Age` is derived separately from the
  resulting DB interval. On every clean confirmation render and consuming POST, the server MUST
  re-inspect and reject before consume when the current DB `inspected_at >= intent_expires_at` or when
  `intent_expires_at > current token_expires_at`; application/client wall clocks MUST NOT establish
  security validity. The server then places that absolute Unix-microsecond expiry and binding hash
  in the clear envelope header before sealing. Plaintext MUST be
  `u16be(token_ascii_length) || token_ascii`. Exact AAD MUST be
  `ASCII("ever-now-web-intent-v1") || 0x00 || 0x01 || u8(key_id_length) || key_id_utf8 ||
  i64be(expires_at_unix_microseconds) || request_nonce_sha256 || origin_posture_byte ||
  u16be(origin_length) || canonical_web_origin_ascii || u16be(path_length) ||
  confirmation_path_ascii`, using the exact
  parsed header bytes; `request_nonce_sha256` is 32 zero bytes only when GATE-002 selects a mode with
  no request nonce. `origin_posture_byte` is `0x00` only for the official loopback compose origin and
  `0x01` for deployed HTTPS. Origin, posture, path, purpose, expiry, and request nonce are authenticated;
  unknown version/key, malformed length/base64, non-canonical encoding, tag failure, or expiry MUST
  fail closed with no legacy/plaintext fallback. One active seal key plus a decrypt-only retained-key
  map keyed by immutable id MUST preserve every intent until its maximum possible expiry; rotation may
  introduce K3 while K1 is live only if K1 remains decryptable, and retirement/reuse before that bound
  MUST fail readiness. A validated retained-key count bound MUST reject further rotation rather than
  drop a live key. Key material and intent plaintext MUST never be logged. For v1,
  `confirmation_path_ascii` is the literal ASCII `/login/verify`: the initial
  `/login/verify?token=<raw_token_hex64>` landing MUST redirect to clean `/login/verify`, exactly
  matching the request-cookie and sealed-intent paths.
  The continuation-authority cookie required by FR-014 MUST use the same active/retained AES-256-GCM
  key-ring and canonical envelope framing, but with the distinct AAD domain ASCII
  `ever-now-web-continuation-v1`, literal path `/login/continue`, its immutable DB
  `resume_authority_expires_at`, and the same raw-token plaintext framing. Verification-intent and
  continuation-authority ciphertexts MUST fail cross-purpose/path substitution even when they contain
  the same token. Deployed/local cookie names and attributes are exactly those in FR-014; raw duplicate/
  folded continuation-cookie fields fail before open, clear the affected cookie, and render the neutral
  unavailable state. Key retention covers the maximum of live verification and continuation-authority
  envelope expiries.
- **FR-038**: Expired login tokens, sessions, admission scope/event state, terminal generic outbox rows,
  and terminal mail-delivery attempt journals MUST have explicit approved retention periods and
  bounded, idempotent cleanup with rows/lag/failure metrics. Cleanup MUST preserve lifetime
  account-creation proof and live pending/leased/retryable/`delivery_unknown` facts. Provider-authoritative
  definite non-acceptance before expiry MUST atomically become terminal `reconciled_no_send` with
  `resolution_kind=provider_definite_nonacceptance`, redact the credential, and retain the exact
  redacted attempt/evidence fact through GATE-005's audit bound. At DB token expiry,
  `delivery_unknown` MUST automatically become terminal `expired` with non-content
  `resolution_kind=unknown_at_expiry`, redact the credential, and preserve its attempt fact until the
  separate GATE-005 audit-retention bound; only then may bounded cleanup remove it. No cleanup retains
  raw token or unnecessary e-mail/PII. Token, generic-outbox, and attempt TTLs may differ: their FKs
  MUST use non-cascading nullable/detachable semantics, an outbox cannot disappear while nonterminal or
  credential-bearing, and a longer-lived attempt MUST first receive an immutable domain-separated non-
  content correlation before its parent FK is detached. Every relative TTL ordering and interrupted
  detach/delete boundary MUST preserve the longer-required fact and remain idempotently resumable.
  A continuation token-link's immutable action-intent/binding/authority-expiry snapshots MUST remain
  until its resume authority is dead and any externally started result is reconciled/applied/compensated.
  Login-token cleanup at equality first makes the authority unavailable and may then detach the nullable
  source-token FK while retaining those non-secret snapshots through continuation cleanup; it MUST NOT
  leave a resumable envelope whose DB authority can no longer be reconstructed or revoked.
- **FR-039**: Metrics MUST distinguish admitted/refused requests by non-PII scope/reason, current
  mail backlog/age, verification outcome class, live/revoked session counts, and cleanup health.
- **FR-040**: API/browser documentation MUST describe 200/4xx/429 contracts, `Retry-After`, cookie
  behavior, launch posture, dev-mail restriction, and which endpoints remain anonymous.
- **FR-041**: The feature MUST add no non-permissive dependency and MUST retain one-command
  self-hosting with only the app and Postgres. Before the first local credential issuance, the official app
  entrypoint MUST concurrency-safely bootstrap versioned generation 1 of a secret bundle in a dedicated persistent
  host-mounted root: admission-digest key, request-binding-grant HMAC key, private-web-caller key,
  X25519 HPKE pair,
  recipient-HMAC key, AES-256 web-intent key,
  one independent 32-byte OS-CSPRNG installation nonce, and independent PostgreSQL bootstrap,
  migrator, issuer, and delivery passwords (each 32
  OS-CSPRNG bytes encoded as exactly 43 base64url-without-padding ASCII bytes). Root/file modes MUST be
  0700/0600. Bootstrap and every rotation MUST first hold a kernel-released advisory `flock`/OFD lock
  on one persistent validated no-follow 0600 regular lock file; no PID/time heuristic or pathname
  deletion may establish ownership. Losers wait for a bounded interval, then recheck manifest/temp/DB
  transition state under the acquired lock; a crashed holder releases automatically. Creation uses one
  deterministic temp basename per final purpose/generation (never a fresh retry name), create-new/no-
  follow temporary files, file+directory fsync, and atomic
  no-replace publication (`renameat2(..., RENAME_NOREPLACE)` on supported Linux or an exact safe same-
  filesystem link/unlink equivalent). The manifest publishes last with the same no-clobber primitive;
  `EEXIST` adopts only a no-follow regular file with exact owner/mode/length/hash, otherwise readiness
  fails without overwrite. If the link/unlink fallback crashes after linking final but before unlinking
  temp, restart under the advisory lock MUST require both names to be the same inode/hash, unlink only
  the exact known temp link, fsync the directory, and adopt final; mismatch fails. Repeated crashes leave
  at most one deterministic temp name per target. The immutable generation-1 manifest has installation-scoped deterministic
  ids `local-v1-{admission,binding,private-caller,hpke,recipient,intent}-1`, `local-v1-installation-nonce-1`, and
  `local-v1-db-{bootstrap,migration,issuer,delivery}-1`. The manifest MUST enumerate the exact regular-file
  set, purpose/type, byte length, and SHA-256 for 32-byte admission key, 32-byte binding-grant key,
  32-byte private-web-caller key,
  32-byte X25519 private key,
  derived 32-byte X25519 public key, 32-byte recipient key, 32-byte intent key, exact
  `installation-nonce.b64u` containing 43 canonical base64url-without-padding ASCII bytes that decode
  to 32 bytes, and each exact 43-byte DB password file; bootstrap validates public/private consistency.
  `bundle_nonce_digest` is exactly 32 bytes
  `SHA-256(ASCII("ever-now-local-installation-v1") || 0x00 || decoded_installation_nonce32)` and is the only
  nonce binding persisted in fresh-install provenance/legacy transition state. Concurrent first boots elect one creator and all
  others validate/reuse the identical complete bundle; partial/lost/replaced/wrong-owner/wrong-mode/
  symlinked material fails readiness rather than regenerating and invalidating live credentials. If no
  manifest was ever published and the database proves zero credential state, known create-new temp
  debris may be safely cleaned/retried; otherwise missing manifest/material requires explicit recovery.
  Long-lived official self-host key rotation MUST NOT overwrite that base manifest or any key. Admission,
  binding-grant, private-web-caller, HPKE, recipient-digest, and intent keys use append-only immutable generation manifests and unique
  `local-v1-{purpose}-{generation}` filenames/ids; the installation nonce and DB-password files remain
  in generation 1. Under the same filesystem advisory lock, a rotation controller first locks a DB `local_keyring_transition`, rejects an active
  transition/ring overflow/id or generation reuse, allocates a generation above the durable high-water
  mark, and records `preparing` with the exact prior DB heads, candidate ids, domain-separated
  fingerprints, and expected manifest digest while the generated secret bytes exist only in memory.
  It then publishes create-new/no-follow files and the immutable generation manifest last using the
  same fsynced atomic-no-replace rules. Missing/mismatched files leave the old DB heads authoritative
  and readiness green only for the old set; the transition is explicitly failed or resumed from an
  exact matching manifest, never regenerated under the same id. A matching prepared/failed/abandoned
  generation is catalogued extra material, not an active key; any unmanifested file or manifest without
  the exact DB transition fails readiness.
  Every affected issuer/web/delivery process MUST load and fingerprint the candidate plus all retained
  keys and report the required non-secret generation capability before one DB transaction atomically
  advances the relevant active/previous/retained heads and marks the transition active. Admission keeps
  exactly one conservative previous bridge and forbids K3 until it retires; intent/HPKE/recipient rings
  may add K3 only within their bounds while every referenced/possibly-live key remains retained. A crash
  before DB activation leaves issuance on the old heads; a crash after activation makes any process
  missing the newly referenced manifest/key fail readiness. Pre-activation rollback abandons only the
  candidate. Post-activation rollback MUST be another locked transition that retains every key already
  referenced and cannot erase the admission bridge; no file is overwritten or key id reused. Retirement
  and any GATE-005-approved file purge require DB-time horizon/maximum intent expiry plus zero live
  credential references and a recorded append-only tombstone/audit transition. Barrier/crash tests MUST
  cover crash before/after advisory-lock acquisition and every temp/file/manifest/DB prepare/activation/
  restart boundary, exact adoption, rollback,
  K1→K2→K3, ring-full refusal, and attempted overwrite/premature retirement.
  Secret
  bytes MUST never use environment variables, default literals, stdout, logs, or generated evidence.
  The Postgres entrypoint waits for the published manifest and reads only its bootstrap password file;
  after database readiness a one-shot bootstrap process uses fixed compiled role identifiers and a
  narrowly scoped bootstrap-owned function whose password argument is bound, exact-base64url43-
  validated, and server-side quoted with `format('%L', ...)` for utility `CREATE/ALTER ROLE`; it is
  immediately revoked/dropped. Client/shell/SQL interpolation is forbidden and quote/backslash/
  metacharacter controls MUST fail safely. This creates `ever_now_migrator LOGIN NOINHERIT`, credential-free
  `ever_now_auth_owner NOLOGIN`, issuer, and delivery;
  only the migrator may explicitly `SET ROLE` to the object owner, and no runtime role is a member of
  either. The owner owns the Feature-007 schemas/functions plus the exact touched public tables
  `account`, `login_token`, `session`, and `mail_outbox` and their sequences/indexes/constraints—never
  unrelated money/domain tables. Fresh creation and backup-gated upgrade transfer/catalog assertions
  MUST converge on that exact ownership while preserving least-privilege runtime grants; before
  irreversible redaction the generated bootstrap authority can transactionally restore prior ownership
  under the recorded rollback plan. Migrations run through that explicit owner role, then bootstrap/migrator projections are
  removed before runtime starts. Every named role has the complete attribute tuple in `data-model.md`:
  runtime/migrator roles are LOGIN but NOSUPERUSER/NOCREATEDB/NOCREATEROLE/NOINHERIT/NOREPLICATION/
  NOBYPASSRLS; owner and post-cutover legacy roles are the same plus NOLOGIN. The durable
  `ever_now_bootstrap` maintenance authority is the exact LOGIN/SUPERUSER/CREATEDB/CREATEROLE/NOINHERIT/
  NOREPLICATION/NOBYPASSRLS exception, owns no application object, and its password file mounts only into
  initialization or the globally locked, fresh-provenance/signed-evidence-gated one-shot maintenance
  runner—not runtime. Catalog drift or adopted excess refuses ordinary readiness and requires that explicit
  audited repair path. Runtime connection/password material is
  file-based—not secret URL/password environment variables—and checked-in/default `ever_now` credentials
  are forbidden. Postgres is internal-network-only by default; any diagnostic host publication MUST
  bind loopback explicitly. File projections MUST give each process only its required DB credential and keys through OS-enforced distinct non-root
  UIDs plus read-only mount/ACL boundaries, no shared privileged group or DAC-bypass capability, so
  issuer/admission, delivery decrypt, migration/bootstrap, and web-intent roles remain separate; negative read
  tests MUST prove each role cannot open every forbidden key. Automatic bootstrap is permitted only in the exact
  official loopback compose posture; public/non-loopback deployments MUST refuse it and require
  approved external secret injection. The default compose-local notifier MUST include a
  built-in credential-safe maildrop in the worker: it atomically creates one credential file in a
  dedicated host-mounted directory with directory mode 0700/file mode 0600, a non-secret filename,
  no stdout/log/public HTTP route, and TTL/redaction cleanup. Before I/O the attempt journal MUST store
  the deterministic final basename and one deterministic per-attempt temp basename,
  `ever-now-maildrop-eml-v1` format version, and SHA-256 of exact bytes. A native unnamed `O_TMPFILE` is
  preferred where supported; the named fallback is that one journaled temp only, never a fresh retry name.
  V1 is ASCII/UTF-8 with CRLF only, no folding/BOM/extra headers/bytes, and exactly:
  `From: Ever Now <no-reply@localhost>`, `To: {canonical_email}`, `Subject: Your Ever Now sign-in link`,
  `Message-ID: <{canonical_credential_ulid}@ever_now.local>`, `MIME-Version: 1.0`,
  `Content-Type: text/plain; charset=utf-8`, `Content-Transfer-Encoding: 7bit`, one empty line, then the
  sole canonical login link and one final CRLF. Each named header/body line ends CRLF. Recipient is
  used only after HMAC verification and link only after HPKE validation; the retained serializer
  reconstructs bytes after restart and constant-time verifies the journal digest before any file I/O.
  Unknown/changed serializer or digest drift quarantines, and every format remains executable while a
  live attempt references it; plaintext message bytes are not persisted separately. Linux delivery
  MUST use directory-relative no-follow/exclusive creation, fsync the temporary file, then perform the
  final FR-042 locked DB recheck/post-wait `clock_timestamp()` and commit exact local-attempt
  `provider_started`; only then may it publish with the same atomic no-replace primitive and fsync the
  directory before recording the DB receipt. An injected slow fsync crossing expiry MUST discard/unlink
  only the exact journaled temp under the directory lock, fsync the directory, mark expired/no-send, and
  publish nothing. `EEXIST`
  may adopt a pre-existing final file only when its no-follow regular-file/mode/ownership and constant-
  time hash exactly match that journal; mismatch quarantines the attempt without reading as content,
  overwrite, or a second credential filename. Repeated crash-after-write/before-publish reopens/adopts
  only that journaled temp after exact no-follow owner/mode/hash validation, so at most the final plus one
  known temp name exists. For the link/unlink no-replace fallback, crash after final link but before temp
  unlink MUST prove both names are the same inode/hash, unlink only the journaled temp link, fsync the
  directory, and adopt final; any mismatch quarantines. The bundle/base/keyring publication protocol uses
  the same deterministic one-temp-per-final and link/unlink crash adoption. Barrier tests MUST create the final immediately before
  publish and prove neither the mail file nor manifest can be replaced. Its raw link is readable only by the local host operator in the
  supported official compose, where no other container mounts the directory. A non-loopback/public deployment
  MUST refuse this local adapter and require an explicitly configured production notifier; Ever Now-hosted
  production uses D13 Novu/Resend. RFC 9180 MUST use exactly pinned Rust
  `hpke` 0.14.0 with only `alloc,getrandom,x25519,chacha`, MIT/Apache-2.0, no `danger` API, and no
  hand-rolled HPKE; lockfile/license/advisory and fixed RFC-vector checks are release gates.
  This one-command filesystem security contract is supported on Linux or WSL2 with the bundle/maildrop
  rooted on a Linux filesystem. Native Windows/Docker Desktop bind mounts are client/test-runner only
  and MUST NOT claim the POSIX owner/mode/no-follow acceptance without an independently specified and
  tested Windows ACL-safe equivalent.
  Configured loopback `EVER_NOW_WEB_URL` is not sufficient proof of local posture: readiness MUST inspect
  the effective web/API listener and Compose/proxy published addresses and accept only canonical
  loopback binds. Wildcard/nonloopback/interface publication or reachability from a sibling container/
  nonloopback interface fails before non-Secure cookies, local bootstrap, maildrop, or dev surfaces run.
  An existing official volume initialized before this bundle cannot use the pristine-install path.
  After the non-synthetic backup gate and a verified writer pause, the operator MUST project its
  current admin credential only as an explicit one-time 0600 local/approved-external import file to
  the bootstrap process. Missing/wrong import fails before mutation. Under the global migration lock,
  that process validates the exact database identity, creates the generated-password principals and
  NOLOGIN owner, transfers required ownership, and records a non-secret pending transition. A second
  connection authenticated from the generated bootstrap file MUST prove the new authority before the
  preserved old admin becomes `NOLOGIN`. The generated-bootstrap session MUST then revoke every
  membership path to that legacy authority, enumerate `pg_stat_activity` by the legacy role's stable
  OID/session-user identity, terminate every such backend—including the controlled import session—and
  requery until zero. It MUST also prove `max_prepared_transactions=0` for the supported deployment or
  enumerate `pg_prepared_xacts` and refuse activation while any prepared transaction is attributable to
  the legacy/admin/runtime writer roles or predates the drain without an approved resolution;
  backend termination alone is not a drain because a prepared plaintext write can commit later. The
  backend and prepared-transaction checks MUST be repeated after the drain barrier and immediately
  before activating `hpke_required`; any survivor, reappearance, or unresolved prepared transaction
  fails cutover while runtime remains stopped. A supported-posture control MUST prepare a legacy
  plaintext write when two-phase commit is enabled and prove activation refuses until it is explicitly
  resolved and the inventory is zero. Only
  then is transition completion recorded and the import projection removed from every container. No secret enters environment/argv/log/evidence,
  preactivation rollback can re-enable the preserved legacy role through the generated bootstrap
  authority, and every such upgrade follows the full drain/cutover path rather than the pristine exemption.
- **FR-042**: A production deployment MUST drain credential-classified outbox rows through the existing
  `Notifier` port and `notifications-novu` REST adapter into the exact hosted-Novu workflow
  `auth-magic-link-v1`, using only its e-mail channel and the active primary Resend integration
  (`providerId=resend`). The workflow MUST be critical/non-suppressible with no digest, delay,
  preference, unsubscribe, in-app, push, chat, or webhook step. Direct Resend calls and any bearer-link
  fan-out are forbidden. It MUST run in a dedicated Novu auth environment with no outbound-webhook
  integration, because provider Activity Tracking otherwise forwards lifecycle events outside the
  workflow step graph; a provider-supported exact per-workflow exclusion is acceptable only with a
  tested fail-closed control. The Resend auth sending domain/integration MUST prove
  `click_tracking=false` and `open_tracking=false`, and the workflow template MUST use no external
  image/font/script/style asset: click tracking rewrites the exact bearer URL and both engagement
  trackers add credential/PII processor records. Novu's separately signed Resend inbound activity
  webhook MAY retain only non-engagement lifecycle events such as sent/delivered/delayed/bounced/
  rejected/complaint under GATE-005. The signed GATE-005 policy MUST fix the request deadline, minimum
  useful post-acceptance lifetime, reconciliation horizon, maximum same-attempt HTTP invocation count, and
  exact backoff array. The array length MUST equal count minus one, and the checked exact
  `provider_attempt_horizon_seconds` MUST equal `count * request_deadline + sum(backoff) +
  reconciliation_horizon`. No invocation or reconciliation may start at or after first claim plus that
  horizon. The adapter MUST have only those bounded retries, provider failure/circuit behavior, and a
  hard refusal to send after token expiry. Each logical delivery MUST persist one stable <=255-byte
  Novu `transactionId`, while each HTTP attempt persists a distinct <=255-byte `Idempotency-Key` plus
  an immutable canonical request-body digest. Only an ambiguous/in-progress replay of that same HTTP
  attempt may reuse its exact body and key; a definitive cached Novu error is terminal no-send for that
  credential and requires a fresh user login request rather than a second attempt key. Launch MUST
  use only `Authorization: ApiKey <NOVU_SECRET_KEY>` from approved secret plumbing—Novu idempotency
  does not apply to other auth modes—and prove API idempotency is enabled
  for the selected Novu organization, its 24-hour completed/error-response cache is at least the full
  signed/derived attempt horizon, and the billing-tier transaction-id retention is also at least that horizon;
  `transactionId` alone is not API-retry safety. A repeated key with a different body, missing
  idempotency enablement, shorter retention, or unexpected region/environment/workflow/integration/
  provider fingerprint or non-API-Key auth fails readiness. An ambiguous/cached replay MUST prove the
  echoed `Idempotency-Key`, `Idempotency-Replay: true`, and one workflow run without logging the key or
  secret. Persist the Novu transaction id plus the authoritative e-mail
  message id/status/provider id as the provider receipt; when Resend activity tracking is enabled,
  persist only the normalized non-content lifecycle status needed for reconciliation.
  After an ambiguous timeout or Novu in-progress 409, the sender MUST reconcile/adopt through the exact
  transaction/message identity and may replay only the same HTTP attempt key/body; if no authoritative reconciliation exists, it
  MUST quarantine the row as `delivery_unknown` until automatic authoritative reconciliation or DB
  expiry and MUST
  NOT blind-retry a potentially delivered login e-mail. If still unknown at DB expiry, it atomically
  becomes terminal `expired`/`unknown_at_expiry`, redacts the credential, and retains only the bounded
  non-content attempt/audit fact.
  Feature 007 exposes no HTTP route, public/private API, or direct-SQL/CLI operator path for manually
  resolving `delivery_unknown`; staff authorization is a separate gated feature. Only the worker's
  automatic provider-authoritative reconciliation may adopt exact accepted proof before expiry or
  record exact definite non-acceptance. Accepted proof sets `sent` with
  `resolution_kind=provider_accepted`; definite non-acceptance sets `reconciled_no_send` with
  `resolution_kind=provider_definite_nonacceptance`, the exact redacted provider transaction/attempt/
  cached-error or terminal message-status evidence, DB resolution time, and worker capability/version.
  Both transitions link the immutable attempt journal, verify exact logical transaction/attempt identity
  and recipient HMAC where a recipient exists, redact credential bytes when terminal, and retain only
  non-content evidence through GATE-005's audit bound. Authoritative definite non-acceptance is terminal
  no-send for that credential because Novu caches error responses for 24 hours. A human assertion MUST
  NOT authorize a resend.
  Work claiming MUST use a durable bounded lease plus attempt journal so crash-before-send safely
  reuses the same HTTP-attempt idempotency key/body, while crash-after-attempt reconciles or quarantines.
  Transport classification is exact. DNS/connect/TLS failure before the request writer is invoked is
  the sole `proven_prewrite` class; it may retry only the same journaled key/body (no new key is needed).
  From the instant the request writer is invoked, even a partial socket write, timeout, EOF, cancellation,
  proxy 5xx, or malformed/missing response is `may_have_written`: it MUST reconcile or replay only the
  exact same key/body under the provider idempotency contract, otherwise remain `delivery_unknown`; it
  MUST never allocate a new attempt key. Valid 2xx with exact receipt is accepted. Novu 409 in-progress
  waits its validated `Retry-After` then reconciles/replays the same key/body. 422/idempotency-body
  mismatch and 401/403/config errors are authoritative definite non-acceptance plus readiness failure;
  an echoed cached error (`Idempotency-Replay: true`) or other provider-documented terminal no-workflow
  status is terminal `reconciled_no_send`. A 429/5xx is terminal only when the selected Novu contract
  proves it is a cached/authoritative non-acceptance; otherwise it is ambiguous and uses the same-key
  path. Fault injection MUST cover before-connect, before-writer, partial-write, full-write/before-
  response, EOF/timeout, 409, 422, 429, 5xx, cached error, invalid receipt, and crash at each boundary.
  Immediately before external I/O, a final transaction MUST use the cross-workflow order: same-browser
  binding advisory lock, affected login tokens by raw hash, outboxes by id, then attempts by id; cross-
  device omits binding and starts at token. It then re-reads supersession, lease, and terminal/resolution
  state; only after
  all waits does it sample one PostgreSQL `clock_timestamp()`. It MUST then require remaining credential
  lifetime to exceed the signed provider request deadline plus signed minimum useful
  post-acceptance lifetime, the signed invocation count remains available, `db_now` precedes the
  attempt's derived absolute horizon, and the scheduled delay equals the indexed signed backoff; it then
  atomically increments `provider_invocations_started` from `n` to `n+1`, clears the due retry fields,
  and marks that exact attempt `provider_started` before commit. Here `0 <= n < count`; after invocation
  number `k=n+1`, another call may be scheduled only when `k<count`, at DB outcome time plus exact
  `backoff[k-1]`. The final invocation reads no backoff element and allows only authoritative
  reconciliation through the absolute horizon/credential expiry. Every call—including exact-key/body
  replay after DNS/connect/TLS/proven-prewrite, partial/full-write, timeout, or crash—consumes a committed
  slot that is never refunded; count `1` plus an empty array permits exactly one call. While attached,
  outbox and attempt copies of policy/horizon/count/next-index/next-instant MUST be equality-constrained
  and atomically updated; detachment retains the attempt copy and drift refuses rather than choosing one.
  `next_backoff_index` and `next_attempt_at` are nullable together. The
  external call may begin only after that commit and only with the committed attempt key/body. Otherwise
  the row becomes terminal expired/no-send and no provider call begins. Reversed-order barriers MUST
  prove an expiry/supersession transaction cannot complete between the final recheck and
  `provider_started`, and that a sender delayed on any lock does not reuse stale pre-wait time or state.
  The provider deadline MUST end before token expiry; the policy is invalid unless link TTL and the
  request-binding-clamped usable interval can satisfy the strict deadline-plus-useful-lifetime guard.
  The trigger MUST use an opaque per-credential subscriber
  id derived from the credential ULID and an inline destination equal to the just-verified canonical
  `to_email`; it MUST NOT reuse a subscriber identity whose stored address could redirect an unknown-
  account login. Reconciliation MUST recompute the recipient HMAC from the actual Novu message recipient
  and match the persisted digest before adoption. Novu subscriber/message cleanup is governed by
  GATE-005. D13's now.ever.co SPF/DKIM authentication and Resend domain warm-up are launch evidence.
- **FR-043**: The raw login link in the delivery queue and every hosted Novu/Resend copy of its
  recipient, trigger request/body, payload, rendered message, or activity record MUST be treated as
  credential material and external-processor PII. Hosted Novu exposes request bodies, payload,
  subscriber targeting, workflow execution, and message content in its Activity Feed/APIs. Runtime
  reconciliation MUST minimize and immediately discard any returned content fields; ordinary access
  and evidence collectors MUST use the adapter's redacted receipt projection and MUST never fetch,
  log, screenshot, or upload recipient/payload/content fields. GATE-005 MUST approve Novu/Resend
  region, access roles, transaction/message/request/subscriber retention, and deletion/purge behavior.
  Every API-request, idempotency, subscriber, transaction, notification, message-content, and activity-
  event object class MUST bind its signed retention value, expiry anchor, maximum age, deletion mode, and
  evidence method to one strict append-only `contracts/provider-deletion-proof.schema.json` artifact.
  Each class deletion mode/evidence method MUST byte-equal the policy's top-level provider deletion
  mode/evidence method; this version does not permit a heterogeneous per-class mechanism. The artifact's
  provider environment/class/object digest, anchor/due/observed times, selected verifier
  kind+identity, authenticated method-specific source, outcome, and canonical proof digest MUST match the
  signed policy. `api-delete` accepts only authenticated deleted/absent-after-delete evidence,
  `ttl-auto-purge` only registered provider-expiry attestation, and the combined mode binds whichever
  signed branch actually proves deletion; equality at `due_at` passes and late/missing/forged/cross-class proof blocks launch.
  If the external retention cannot meet the approved bound, launch fails. The database field MUST use
  `hpke-rfc9180-v1`: RFC 9180 Base mode with DHKEM(X25519,
  HKDF-SHA256), HKDF-SHA256, and ChaCha20Poly1305 (suite ids `0x0020/0x0001/0x0003`), OS-CSPRNG fresh
  encapsulation, and exact info bytes `ever-now-mail-credential-v1`. AAD v1 is byte `0x01`, the 16 raw
  bytes decoded from a new credential-row ULID (the existing outbox PK remains BIGINT), the 32 bytes
  decoded from the existing canonical lowercase 64-hex login-token hash, recipient-digest version
  byte `0x01`, 32 persisted HMAC-SHA256 recipient-digest bytes, template-kind byte `0x01` for magic
  link, `origin_posture_byte` (`0x00` official local compose, `0x01` deployed HTTPS), u16be origin
  length, exact `canonical_web_origin_ascii`, and signed big-endian i64 expiry Unix microseconds.
  Recipient digest v1 is
  `HMAC-SHA256(key, ASCII("ever-now-mail-recipient-v1") || 0x00 || canonical_email_utf8)` with its non-secret key id
  persisted for audit/rotation. Before HPKE open or provider I/O, the delivery worker MUST canonicalize
  the stored `to_email`, recompute that HMAC with the referenced recipient-digest key, and constant-time
  compare it to the persisted digest. Missing/reused/retired digest key, invalid address, or mismatch
  MUST quarantine/fail closed with no provider call. The issuer receives only the active delivery
  public seal key plus active recipient-digest key and emits key id, 32-byte encapsulated key,
  ciphertext/tag, and format version.
  HPKE plaintext v1 MUST be exact bytes
  `0x01 || u16be(canonical_origin_length) || canonical_web_origin_ascii || raw_token_hex64`, where the
  origin has no userinfo/path/query/fragment or trailing slash and is either (a) the validated deployed
  `EVER_NOW_WEB_URL` HTTPS origin or (b), only in the exact official local-compose posture, HTTP with host
  exactly `localhost`, `127.0.0.1`, or `[::1]` and an optional explicit decimal port. Every other HTTP
  or non-loopback origin MUST fail readiness. `canonical_web_origin_ascii` uses one exact v1 grammar,
  not whichever serialization a URL library happens to choose: the configured value is 9..914 ASCII
  bytes and MUST already equal `lowercase_scheme || "://" || canonical_host || optional_port`, with no
  whitespace/control, percent escape, userinfo, path bytes after authority (including trailing `/`), query, fragment, or trailing DNS
  dot. Scheme is exact lowercase `https` (deployed) or the local-only `http`. A DNS host is 1..253
  ASCII bytes of dot-separated 1..63-byte lowercase labels, each starting/ending alphanumeric and
  containing only lowercase alphanumeric or interior `-`; IPv4 is four shortest decimal 0..255 octets with no
  leading zero; IPv6 is bracketed lowercase RFC-5952 text (local accepts only exact `[::1]`). A port is
  1..65535 shortest decimal with no leading zero and is omitted for scheme default 443/80; a nondefault
  port is `:` plus those digits. Readiness reparses and reconstructs these bytes and rejects unless
  byte-identical; Rust and Node consume the same versioned accepted/rejected vector file and MUST emit
  identical posture byte, origin length, and origin bytes. The 914-byte maximum plus the fixed 20-byte
  `/login/verify?token=` suffix and 64-byte bearer is exactly the RFC-5322 998-octet unfurled 7bit body-
  line limit; 915 fails readiness and no local/hosted transport may silently fold or re-encode it. After open, delivery MUST require both AAD posture/origin
  and plaintext origin to equal the current approved posture/origin, hash the exactly 64 lowercase-
  hexadecimal ASCII token, and constant-time match
  the persisted canonical token hash, then construct the only v1 link as
  `canonical_web_origin || "/login/verify?token=" || raw_token_hex64` with no percent encoding, extra
  parameter, fragment, whitespace, or newline. Any mismatch quarantines with no provider call.
  Only the delivery private-key role may open stored payload; the issuer may call a seal-only insert
  boundary but cannot select ciphertext or decrypt it. Unknown versions/suites, malformed lengths,
  AAD mismatch, tamper, or wrong key MUST quarantine/fail closed without plaintext fallback or retry.
  Ordinary views MUST redact it. The key ring MUST have one active public seal key and a decrypt-only
  retained private-key set keyed by immutable id; every referenced key remains available until all its
  rows are sent/expired/redacted under GATE-005. K1 -> K2 -> K3 rotation while a K1 row is live MUST
  retain K1 rather than overwrite a two-slot configuration, and key-id reuse or premature retirement
  MUST fail readiness. Recipient-digest keys follow the same referenced-row retention/no-reuse rule
  and are available only to issuer/migration and delivery, not ordinary readers. Validated ring-size
  bounds MUST reject rotation instead of dropping a referenced HPKE or digest key. The claim “raw
  token never appears in the database” MUST NOT be made while queued delivery ciphertext exists.
  Rollout MUST inventory pre-feature plaintext login-template rows and stop old writers from creating
  more through a DB-owned credential-writer cutover. The existing `mail_outbox.body TEXT NOT NULL`
  becomes the fixed non-secret value `[credential:hpke-rfc9180-v1]` after sealing; it is never nulled.
  The exact v1 subject bytes are ASCII `Your Ever Now sign-in link`. A legacy row is structurally valid
  only when its canonical recipient equals the live login-token row's canonical address, its subject
  equals those bytes, its body contains exactly one
  line equal to the canonical v1 link above and no other URL/token-shaped value, the extracted token's
  SHA-256 equals that live row's stored hash, and DB time is before that row's unchanged expiry. A
  restricted migration role may atomically HPKE-seal that exact v1 plaintext and replace its body;
  expired, malformed, ambiguous, wrong-origin, or otherwise unconvertible rows MUST be terminally
  suppressed/expired and redacted, never blindly delivered or extended. A row already at DB expiry becomes
  `expired`/`expired_before_send`; every other unconvertible row that never crossed `provider_started`
  becomes `reconciled_no_send` with the distinct checked
  `resolution_kind=legacy_migration_suppressed_invalid`, a fixed non-content validation-reason code, and
  migration/version identity. That transition creates no delivery attempt and MUST NOT record or imply
  provider acceptance/non-acceptance evidence; the DB constraint forbids the resolution when any provider
  transaction, attempt, or receipt exists. Before any non-synthetic migration/cutover mutates data, the real migration runner MUST
  fail closed before acquiring its global lock, executing DDL, transferring a role/object, or changing
  data unless invoked as `ever-now-migrate --evidence <absolute-path>`. The secret-free evidence file MUST be
  RFC-8785 canonical JSON and conform byte-for-byte to the strict, unknown-field-rejecting normative
  `contracts/migration-evidence.schema.json`; its adjacent `.sig` envelope MUST conform to
  `contracts/migration-evidence-signature.schema.json`. Exact member names/types/encodings/counts,
  16,384/2,048-byte limits, duplicate-key/BOM/float/trailing-byte rejection, UTC-microsecond timestamps,
  lower-hex SHA-256 digest, base64url-no-pad 64-byte Ed25519 signature, and 24-hour evidence/backup plus
  30-day rehearsal freshness bounds follow the Artifact contract in `data-model.md`. Semantic validation
  also requires calendar-valid instants, u64 system id, safe JSON counts, rehearsal backup-id+destination
  equality, exact signed invalid/collision/legacy/plaintext/guest-exposure counts, under-lock inventory
  digest/count recheck using exact `SHA-256("ever-now-migration-inventory-v1" || 0x00 ||
  RFC8785(counts))`, a typed canary scanner receipt with detected=true/exported-value-count=0, and the
  fixed release-controlled canonical signed
  `/etc/ever-now/ever-now-retention-policy-v1.json` matching `contracts/retention-policy.schema.json`. Evidence
  policy id/digest/media maximum must match that artifact and purge deadline is bounded by it; artifact
  generation/previous digest plus append-only full generation/key/policy-id journals reject substitution,
  removed or reactivated trust history, policy-id reuse, downgrade, replacement, and forks.
  Approval MUST resolve only through the fixed release-controlled
  `/etc/ever-now/migration-owner-trust-v1.json` conforming to
  `contracts/migration-owner-trust.schema.json`, verified by the release-embedded Ed25519 root public key/
  fingerprint/minimum generation and the journaled full generation/digest/key history. Policy issue time
  and current locked DB time must both be within the active signing key's validity. Caller/evidence/DB/
  environment-supplied keys are forbidden; unknown/revoked/expired keys, self-supplied/replaced/forked/
  downgraded stores, noncanonical bytes, identity/chain mismatch, stale evidence/backup/rehearsal,
  missing/extra fields, invalid signature, or replay MUST refuse. After cryptographic preflight and after
  acquiring the global migration lock, the runner MUST re-read and revalidate files, trust high-water,
  DB clock/identity/chain, then use one first committed guard transaction to create-or-exact-validate only
  the fixed migration-guard journal metadata and atomically insert a UNIQUE evidence id plus evidence/store
  digests, approval key id/fingerprint, store generation, normalized never-dropping trust-key history,
  unique never-reused policy id, and the already-completed typed rehearsal-copy destruction receipt. No
  application DDL/role/data mutation may precede that reservation. A conflict loses; a crash
  after reservation consumes the evidence and requires a new signed id. Disposable CI has no attestation
  or bypass: it uses the same globally locked catalog-empty single-use FR-010 fresh-provenance path, and
  any nonqualifying database requires this signed evidence. External restore validity remains owner/
  operator evidence, but the executable gate MUST consume and validate its signed manifest.
  The manifest MUST attest a verified recent restorable backup at its destination, recorded restore
  point/id+timestamp, restore rehearsal/evidence appropriate to the environment, dry-run inventory counts,
  named owner, and rollback/forward-recovery procedure. Because that pre-redaction backup may contain plaintext links
  and full recipients, it is credential-bearing media: encryption in transit/at rest, least-privilege
  access with no ordinary query/log/artifact projection and an GATE-005 deadline no later than
  `backup.finished_at + backup_media_max_age_seconds` are mandatory. The manifest schedules destruction;
  an append-only non-content receipt must later prove the exact media/destination/policy/method and
  `destroyed_at <= purge_deadline`. Missing/late receipt alerts and blocks later destructive migration/
  release evidence without taking serving traffic down. A restore rehearsal runs isolated with provider/dev sender disabled and no
  outbound network, injects a synthetic secret canary, proves the scanner detects it without output, and
  exports only credential-free result metadata. Disposable isolated CI databases and the globally locked
  pristine migration session of a provenance-proven never-initialized official install are the only exemptions; the
  latter ceases immediately when the marker is consumed or any user/domain/credential state exists.
  Additive preactivation rollback keeps the new schema inactive; after sealing/redaction/suppression,
  erased plaintext is not reversible in place, so recovery MUST restore the recorded backup into an
  isolated sender-disabled/no-egress database, reconcile and scan forward before re-running cutover, and
  purge it on the approved schedule. This specification authorizes no
  real data change. Launch/key cutover requires capability evidence and zero plaintext credential rows.
- **FR-044**: Production images and the public web proxy MUST be structurally unable to expose
  `/v1/dev/mail`, even if `EVER_NOW_DEV_MAIL=1` is set accidentally; API loopback binding alone is not
  sufficient because the web server proxies `/v1`.
  Launch-auth E2E MUST boot the production web build/image and obtain mail only through a private,
  capability-protected synthetic provider sink that is not compiled/routed as a public Ever Now endpoint,
  never prints credentials, and is inaccessible through the production web proxy.
  Release evidence MUST additionally exercise hosted Novu/Resend in staging against an
  operator-controlled synthetic inbox pre-seeded only in the isolated harness as an eligible synthetic account
  with the real typed creation-proof shape and no live payment/card/provider operation, reconcile the logical transaction/attempt receipt, and prove
  exactly one still-live delivery. A secret-isolated staging controller—not the evidence collector—
  MUST read that single inbox message in memory, render it in a browser, require the exact subject and
  exactly one canonical unrewritten approved-origin link with zero tracking/external-resource request,
  complete inspect→clean `/login/verify` confirmation→consume through the
  production web artifact before expiry, and discard the link/message without printing/uploading it;
  evidence records only redacted pass/fail and DB/provider/browser times. The synthetic sink remains
  the deterministic CI gate; it is not evidence that the selected provider adapter itself works.
- **FR-045**: Deployed cookie security and trusted-source resolution MUST use an explicit trusted
  proxy/origin contract. Untrusted `x-forwarded-proto`, `x-forwarded-for`, or equivalent headers
  MUST NOT set `Secure` policy or rate-limit identity. Local HTTP requires effective loopback-only
  listener/publication evidence; URL text or `localhost` DNS resolution alone cannot establish it.
- **FR-046**: Login/verification responses MUST be `no-store`; session/private API and SSR responses
  MUST be `private, no-store`, including any rendered account e-mail.
- **FR-047**: Cookie-authenticated mutations MUST enforce a documented CSRF/origin defense compatible
  with same-origin no-JS forms, and deployed `EVER_NOW_WEB_URL` MUST validate as an approved HTTPS origin.
  Before body parsing, credential lookup, forwarding, or mutation, the web edge MUST inspect the raw
  physical `Origin` header fields. Exactly one field and one value are required; `Referer` is never a
  fallback. Missing, `null`, duplicated, comma/folded, malformed, whitespace/non-ASCII, or otherwise
  noncanonical input returns 400 `origin_ambiguous`; one canonical origin different from the configured
  byte-exact `origin-v1` origin returns 403 `origin_forbidden`. Trusted forwarded headers MUST NOT supply
  or rewrite this value. Accepted no-JS form mutations use exactly
  `application/x-www-form-urlencoded`; JSON mutations use exactly `application/json` as declared per
  route. `text/plain`, `multipart/form-data`, missing, parameterized, duplicate, or comma/folded
  `Content-Type` is rejected with 400 `content_type_invalid` unless a future route's normative contract
  explicitly adds it. Every failure is `private, no-store`, leaves cookies intact except FR-018's
  ambiguity clearing, and causes zero API/domain mutation.
- **FR-048**: Security-critical Postgres/concurrency/migration tests MUST fail setup when PostgreSQL
  is missing; local “return/skip and pass” output is not acceptable proof.
- **FR-049**: The Feature 007 OpenAPI contract, including normative `x-money-route-policy`, MUST be
  validated and checked against the assembled router, generated route-policy inventory, and current API
  docs for method/path/status/body/header/security/posture/non-mutation behavior in preflight/CI. Every
  current identity-bearing money mutation is listed; a new/unclassified mutation fails drift and stays
  closed by default.
- **FR-050**: Handle allocation MUST implement GATE-007's payment/soft-hold/eligibility rule; the
  current free direct claim MUST NOT be called product-complete unless it is explicitly selected.
- **FR-051**: Root `specs/007-identity-magic-link/` MUST be the authoritative Spec Kit discovery path.
  The retained `.specify/specs/007-identity-magic-link/` compatibility mirror MUST contain the exact same
  relative file set and generated bytes, with only the declared canonical-to-legacy repository-link depth
  projection permitted, enforced by a path-sorted SHA-256 drift guard. Discovery MUST scan only root
  `specs/*/spec.md`, require Feature 007 exactly once, and retain a known-bad in-memory manifest with Feature
  007 omitted that demonstrably fails; the legacy mirror MUST NOT rescue the omission.
- **FR-052**: Feature 007 MUST publish the strict machine contract
  `identity-write-route-inventory-v2-slot-refuse-v1` while preserving the immutable
  `identity-write-route-inventory-v1-preserve-200-incompatible` baseline for compatibility evidence. V2
  MUST declare the exact refusal, seller appeal, staff decision, and legacy 410 tombstone method/path/
  operation/request/status/result/authority semantics shared with Features 011/012. One fixed generation
  activates atomically; a v1/v2 method, status, operation, or result mixture fails startup and CI before a
  handler can run.
- **FR-053**: The only reciprocal signed-out payment continuation dependency MUST be named exactly
  `F010-IDENTITY-CONTINUATION-PORT-v1` and match `contracts/identity-continuation-port.schema.json`.
  It has only `getIdentityBoundActionStatus` and `resumeIdentityBoundAction`; caller capability, three-field
  authority-resolution input, Feature-010-derived downstream tuple/key, four coarse statuses, and absent-port
  failure MUST byte-match Features 010/011. Current Feature 010 T075 and any old identifier, public operation,
  caller selector, extra field, reordered signature, or status spelling are required mismatch fixtures and
  MUST leave resume `feature_dependency_unavailable`.
- **FR-054**: The account/proof/domain/ledger/outbox application transaction for one qualifying capture MUST
  also append exactly one immutable `identity.account_created_from_qualifying_capture.v1` source event with a
  stable unique source-event id and the exact Feature 007/010/012 correlations in
  `contracts/account-created-source-event.schema.json`. The event contains no e-mail and is the only source
  Feature 011 may inbox/dedupe into its non-authoritative action-intent/account evidence relation. Crash before
  commit emits nothing; crash after commit replays the same event id; duplicate delivery inserts one inbox/
  evidence row; reconciliation repairs only a missing relation and never creates or authorizes an account.
- **FR-055**: `apps/web/e2e/expected-ids.launch.json` MUST be the exact reviewed launch manifest. It MUST name
  six distinct signed-out post-capture lifecycle instances—bid, rank claim, listing, floor, pause, and slot
  confirm—and each MUST independently prove neutral initiate, qualifying capture/account proof/source event,
  zero settlement-created browser session, explicit magic-link verification, and exactly-once execution of
  the original frozen action. A combined journey, pre-provider-only matrix, missing lane, duplicate ID, or
  one lane standing in for another MUST fail manifest/report validation.
- **FR-056**: T104-T106 evidence MUST compose Feature 008 rather than write an ad-hoc parallel evidence format.
  The sole release bundle path is `evidence/007-identity-magic-link/<source-sha>/feature-evidence.json`, validated
  by Feature 008's canonical schemas, requirement trace, test/corpus/state/deployment manifests, checksums, and
  exact-success aggregator. Wrong SHA/schema, zero selected, selected/executed mismatch, failed, skipped,
  cancelled, timed-out, absent, pending, retried, missing report, omitted route, and aggregate-result mutations
  MUST each be applied from the strict committed JSON-pointer mutation matrix and fail for the intended reason
  before the positive exact-SHA bundle can pass; self-reported rejection labels are not evidence.
- **FR-057**: Public `contracts/openapi.yaml` MUST contain none of the four private web-caller paths. They live
  only in `contracts/openapi-internal.yaml` under the dedicated internal server and private capability. Public
  documentation/client generation MUST consume only the public document; public/private path intersection,
  a private operation in a generated public client, or an internal server replaced by a public origin fails
  contract drift. The assembled public proxy continues to return 404 without forwarding.
- **FR-058**: Under D88, every public read and claim involving a retired handle MUST return the same reason-free
  410 without retirement reason, prior owner, release eligibility, or history. Feature 007 MUST NOT release,
  reassign, unreserve, or infer staff authority from login/session/claim input. Retired release remains blocked
  until Feature 011 publishes a distinct audited staff action/capability contract; reserved-handle release is
  unauthorized. If an approved retired handle is later reissued, the new identity inherits no prior profile,
  history, feedback, rank, sales, ownership, or authorization relation.
- **FR-059**: Under D87 and D109, the v2 buyer-refusal and seller-appeal boundaries MUST accept no evidence
  at creation and MUST never accept file bytes, multipart bodies, data/file URLs, embedded base64,
  object-storage upload tokens, storage locators or provider attachments. Files enter only through Feature
  027's upload route. Any later evidence cross-reference owned by Feature 015 is limited to typed normalized
  links, bounded free text and, for the seller's appeal once Feature 027 is approved, **server-issued Feature
  027 upload ids**. The buyer-refusal boundary stays evidence-free: under D76 a refusal is one step with no
  staff, no buyer evidence step or no-show claim flow is ruled, and D109 makes no upload a condition of the
  refund. A reciprocal schema that accepts bytes or client locators fails drift and the affected route remains
  unavailable; one that accepts Feature 027 upload ids on the seller's appeal evidence is compatible.

### Plugin and Contract Surface

- **Owner**: core `ever-now-auth` + the axum action layer; identity is not a product plugin.
- **Consumes**: PostgreSQL transaction/clock; core handle validator; mail-outbox contract.
- **Exposes**: login admission, token verification, session resolution/revocation, account/handle
  resolution, and the identity result consumed by action handlers.
- **Must not consume**: auction/ranks/profile/wallet plugin internals. Those handlers consume the
  core identity result; auth never reaches upward into them.
- **Wire contracts**: `contracts/openapi.yaml` is normative for public auth/account/handle endpoints and
  machine route overlays; `contracts/openapi-internal.yaml` exclusively owns private web-caller operations;
  the strict JSON schemas own reciprocal continuation, route-generation, account-event, and Feature 008
  composition bytes. These contracts do not claim the repository already implements or publishes them.

### Key Entities

- **Account**: stable id, normalized proven e-mail, optional one-time handle, creation proof/time.
- **LoginToken**: token hash, normalized address, expiry, consumed time, creation/admission link.
- **LoginAdmissionScope**: one locked, pseudonymous address/source/provider policy subject with its
  validated limit, window, version, and cleanup metadata; never a raw session/login token.
- **LoginAdmissionEvent**: one bounded current-window admission fact linked to a scope and request;
  expired events are pruned without scanning permanent token history.
- **LoginAdmissionPolicy**: the database-owned active policy/digest-key head plus conservative
  transition metadata that every writer must match before readiness.
- **Session**: token hash, account id, created/expiry/revocation times.
- **MailOutboxLogin**: durable one-time message fact linked to the admitted token without exposing
  the raw credential through diagnostics.
- **AuthPosture**: boot-time compatibility/launch state reported without secrets.
- **GuestMoneyExposure**: pre-activation audit result for every guest-owned identity/money resource
  in the route inventory—listings/profiles, bids, rounds/winners, claims, slots, ledger, and outbox
  effects—requiring GATE-003's disposition.
- **GuestWriteGate**: one database-locked open/closed epoch consulted in the same transaction as
  every compatibility guest money write; it makes the post-close exposure audit stable.

## Success Criteria *(mandatory)*

- **SC-001**: The exact two-pool/32-request control admits exactly the configured five requests and
  persists exactly five token/mail pairs in 100 consecutive runs; no run exceeds five, including an
  earlier-started transaction that acquires its scope lock after a later-started transaction records.
- **SC-002**: A 15-minute application-clock skew in either direction changes neither admission nor
  token/session expiry decisions; lock waits crossing a window/expiry boundary use one post-lock DB clock
  sample and cannot authorize from a stale transaction timestamp.
- **SC-003**: Known and unknown addresses have identical success/refusal schema, status class,
  headers, and account-neutral copy; automated review finds no account-existence oracle.
- **SC-004**: One million expired token/admission rows do not cause a historical sequential scan in
  admission. A 1,000-request distinct-address/source burst records throughput, DB lock-wait p50/p95/
  p99, endpoint latency p50/p95/p99, and timeout/error counts; the bounded plan meets the declared
  launch capacity budget without an unmeasured singleton provider-lock bottleneck. The candidate
  budget and pass/fail rule MUST be committed before the qualifying run begins; changing either after
  measurement invalidates that run and requires a fresh one. This and every other qualifying performance
  run also loads the versioned deterministic power-law corpus with at least 100,000 profiles, 100,000 rank
  claims, 100,000 tags, and 100,000 bids and records its seed/version/digest/counts/distribution.
- **SC-005**: Concurrent consume of one token has exactly one winner for an existing eligible account.
  Pure-login verification for an unknown mailbox consumes only that token, returns `account_required`, and
  creates zero continuation/action/account/proof/session/provider/domain/ledger state. Two distinct live
  acquisition tokens for one frozen action serialize into no account/proof/session and exactly one bounded
  paid-signup continuation; after qualifying capture creates the account/proof and applies the exact
  Feature 010/012 correlations,
  ordinary verification can mint its session. An earlier-started verifier that acquires after an expiry-boundary
  wait cannot consume using stale time. Replay, expiry, revocation, unknown token, duplicate/equal/different
  credential ambiguity, same-account rotation, and live-A/unknown-B switch refusal all match the
  normative contract with zero account/proof side effect on refusal. Scanner GET and forwarded-link
  cancel create no session; confirmation identifies the target mailbox and follows GATE-002's binding decision.
  - **Note (D105)**: SC-005's pure-login sentence (an unknown mailbox's token returns
    `account_required` and creates zero account) and its acquisition sentence (two tokens "serialize into no
    account/proof/session" until qualifying capture creates the account) are the reading D105 binding
    constraint 1 flags; see the D105 note beside FR-014, which holds all of FR-014 until it is decided.
    Whether a sign-in link may create an account is **OPEN**, so
    nothing is built or accepted against SC-005 until it is decided.
- **SC-006**: Both named Playwright postures are terminal green on the same exact commit. Target
  posture proves signed-in success, identical existing/new signed-out 202 continuation status/body/timing,
  one bounded intent plus permitted notification-mail effect with zero payment-provider checkout/charge,
  direct domain, or ledger mutation, dead-session 401,
  neutral known/new 429 plus integer `Retry-After` and zero mutation on every acquisition route,
  and six distinct manifest-bound post-payment account/owned-action lifecycles from
  `apps/web/e2e/expected-ids.launch.json`—one each for bid, rank claim, listing, floor, pause, and slot
  confirm—with no shared instance satisfying two lanes; the v2 post-purchase matrix separately proves buyer
  refusal 202 only for the persisted buyer's current session, seller appeal 202 only for the persisted seller's
  current session, audited-capability staff decision 200 with no direct money, legacy `/resolve` reason-free
  410, and signed-out/body-actor/login-token/continuation-authority 401 with zero freeze/domain/ledger/outbox
  mutation, all using release Rust binaries plus the production web artifact and private synthetic
  mail-provider sink; compatibility posture proves its deliberate guest controls. A qualifying report
  exactly matches its reviewed/versioned posture baseline from executed result objects, has one terminal
  pass per ID and zero skips/empty results/root errors; manifest+report shrinkage cannot pass. Each
  posture loads the same versioned deterministic power-law corpus with at least 100,000 profiles,
  100,000 rank claims, 100,000 tags, and 100,000 bids; evidence records seed/version/digest/counts/
  distribution and proves explicit auth actor fixtures coexist without changing corpus semantics. Each
  posture also matches a reviewed/versioned per-test actor manifest: guest fixtures are credential-free
  and assert no session/account/handle mint, buyer/seller fixtures are explicit, and no helper has a
  default or auto-login. A control that preserves all manifest-derived `N` compatibility IDs but changes one reviewed
  guest test to authenticated MUST fail the evidence parser. The same exact
  candidate MUST additionally deliver through hosted Novu/Resend staging to an owner-controlled
  synthetic inbox with one reconciled logical transaction/attempt receipt and exactly one still-live
  arrival whose secret-isolated controller completes the production-artifact inspect→clean-confirm→
  consume journey; only redacted outcomes/times reach evidence and no credential reaches logs/uploads.
- **SC-007**: A scan of Ever Now-controlled logs, traces, metrics, CI artifacts, browser-readable storage,
  token/session tables, and approved ordinary outbox queries finds zero raw login/session tokens,
  request-binding grants, sealed web-intent envelopes, or sealed continuation-authority envelopes. The
  explicitly GATE-005-bounded Novu/Resend processor copies are classified, not falsely counted as
  Ever Now telemetry, and none is fetched into evidence. The one credential-classed
  delivery payload is access-restricted and is redacted/purged by the approved lifecycle. Referrer,
  navigation/history, proxy access-log, and failed-verification controls also find zero token leakage.
  Before scanning candidate evidence, the identical scanner MUST receive exact synthetic raw login-
  token/session-token/request-binding-grant/web-intent/continuation-authority/full-email canary bytes through a secret local input and detect those exact bytes
  plus token-bearing URL/query/header/JSON/cookie contexts in an isolated never-uploaded fixture. The
  fixture MUST contain legitimate SHA-256 values in named hash columns beside the raw leaks and prove
  no hash false-positive. It reports only non-zero class/count—not canary values. Database evidence
  separately verifies sensitive-column/view/privilege boundaries and raw-value absence while allowing
  the named hashes, so empty input, a 64-hex allowlist, or a no-op scanner cannot produce a false pass.
  Every secret-bearing child stdout/stderr is locally suppressed/captured and included before upload;
  a generated non-canary run bearer printed by the child MUST be detected locally but absent from the
  remote job console and every upload.
- **SC-008**: Production activation records zero unresolved guest-money exposures or an explicit
  approved disposition for every exposure after a recorded transactional guest-write close.
  In a close-versus-write barrier test, each write is either committed before the epoch and counted
  or refused; none can appear after the audit snapshot.
- **SC-009**: The complete browser journey succeeds without JavaScript reading the session token;
  the cookie has all required attributes and logout invalidates it.
- **SC-010**: Requirement, task, API-contract, migration, unit/integration/E2E, docs, retention, and
  observability traceability has no unowned requirement.
- **SC-011**: Canonical discovery finds Feature 007 exactly once under root `specs/`; removing its `spec.md`
  from the in-memory discovery manifest makes the guard fail even while the legacy mirror remains. Every
  canonical/legacy relative path and file hash matches, and one-byte/file-set drift fails with the exact path.
- **SC-012**: The valid v2 route fixture matches Features 011/012 exactly. Mutating dispute 202 to v1 200,
  making `/resolve` executable/200, dropping appeal/decision, or combining any v1/v2 field makes both schema
  validation and route-generation startup/CI validation fail before handler registration.
- **SC-013**: The valid `F010-IDENTITY-CONTINUATION-PORT-v1` fixture passes reciprocal comparison; the old
  identifier, current T075, any extra caller selector, missing/reordered operation/input/output, or changed
  status fails with resume still unavailable and zero provider/domain/ledger/account/session effect.
- **SC-014**: A 32-way duplicate delivery plus crash-before/after-commit account-birth matrix produces exactly
  one account, proof, qualifying capture application, source event id, Feature 011 inbox row, and
  non-authoritative evidence relation. Missing source event, a new event id on replay, non-capture evidence,
  or reconciliation that grants authority fails.
- **SC-015**: The exact launch manifest and executed report contain six distinct post-capture lifecycle IDs;
  each independently reaches its original frozen action only after qualifying account birth and later explicit
  verification. Removing, duplicating, renaming, skipping, or replacing any one with a pre-provider-only case
  fails while the other five remain green.
- **SC-016**: Feature 008 validates the exact-SHA Feature 007 bundle and exact-success aggregate only when every
  declared blocking job has selected=executed>0 and result success. Each wrong-SHA/schema and failed/skipped/
  cancelled/timed-out/absent/pending/retried/zero/missing-report/omitted-route mutation is independently red.
- **SC-017**: Redocly reports zero warnings for both public and internal OpenAPI documents; the four private
  operation paths appear only in the internal document. A generated public-client path intersection or public
  server substitution is rejected by the contract drift control.
- **SC-018**: Retired-handle public read/claim fixtures are byte-identical reason-free 410s for every retirement
  cause; authenticated owners, ordinary staff, and claim callers cannot release them. Missing Feature 011
  reciprocal staff action stays unavailable, reserved release always fails, and a reissue fixture proves zero
  inherited identity/history/feedback/rank/sales links.
- **SC-019**: Refusal and appeal contract/schema fixtures reject multipart, file/blob/data URL, base64 payload,
  upload token, storage locator, provider attachment, and an `evidence_uploads=true` refusal or appeal
  *creation* declaration. Creation carries no evidence; separately authorized later evidence accepts only
  typed normalized link/free-text inputs and, on seller appeal evidence, server-issued Feature 027 upload ids
  (a positive fixture once Feature 027 is approved).

## Decisions Required

- **GATE-001 — Account birth (partly ruled; legacy disposition still blocking)**: The payment-creates-the-account
  ruling selects successful provider-confirmed payment as the sole new-account birth event.
  Signed-out money initiation collects the e-mail at the payment step; an existing canonical mailbox
  starts no charge and receives a neutral mailbox-controlled login continuation, while a new mailbox
  receives the paid continuation and creates its account/proof only after settlement. Settlement itself
  does not mint a browser session: the still-live token must then pass ordinary explicit verification,
  whose single consume winner creates the session. Consequently a post-purchase slot dispute is not a
  guest/acquisition continuation lane and requires that live session account to match the persisted buyer;
  neither body identity nor any login/continuation credential substitutes. Magic-link verification alone never creates an unknown account. Still rule how pre-feature accounts,
  sessions, and handles in `legacy_unruled` proof state remain accessible/eligible, are explicitly
  evidence-qualified, grandfathered with a decision reference, or restricted. No e-mail match may be
  invented as login/payment proof. D12 alone does not answer this.
  - **Partially resolved by the payment-creates-the-account ruling (it has no D-number), D83 §3 and D93 (a)**: provider-confirmed payment is the sole new-account birth; an existing canonical mailbox starts no charge and receives a neutral mailbox-controlled login continuation; on the D83 Payment Element path the account is minted on the provider webhook, never on browser return; an Operator's genesis is its first purchase, or the $5 Account Activation SKU when there is nothing to buy. **Still open — not ruled**: the disposition of pre-feature `legacy_unruled` accounts, sessions and handles (accessible / evidence-qualified / grandfathered / restricted). **Attribution correction**: the ruling's words are *"If an account already exists with the email the user entered at the payment step, we do NOT proceed with the payment — we ask the user to log in instead. Add rate limits and all required protections."* The **neutral** shape of that login continuation ("we've sent a sign-in link to that address", sent either way, so a stranger learns nothing) and its constant timing are SPEC's recorded default mitigations for the account-existence oracle (mitigations (1)–(2) recorded with the payment-creates-the-account ruling) — they may be overruled; they are not ruling text. Rate limits come from the ruling.
  - **Note (D105)**: four phrases above are the same SPEC reading that D105 binding
    constraint 1 flags: "the sole new-account birth event", a new mailbox that "creates its account/proof
    only after settlement", "Magic-link verification alone never creates an unknown account", and "the sole
    new-account birth" in the partial resolution. The ruling's words
    say an account is created after payment. They do not say payment is the
    only way, or that a sign-in link may not create one. Whether a sign-in link may create an account is
    **OPEN**; see the D105 note beside FR-014. The legacy disposition stays open as well.
    The same pointer sits wherever this package states that reading (payment as the only way a new account
    is born, a sign-in link that may not create one, or an unknown mailbox that stays without an account
    until it pays):
    - this file: the Product Boundary's "account birth is now ruled payment-only", User Story 2 acceptance
      scenario 3 (both halves), User Story 4, FR-014, FR-023, SC-005 and the assumptions;
    - `tasks.md`: T001, T041, T050, T058, T059, T060, T104, T105, T106 and T107 (separately, every task that
      builds or proves FR-014 behaviour carries a D105 hold note, listed in the checklist's FR-014 trace row);
    - `checklists/requirements.md`: the Decision Status table's GATE-001 row, CHK006, CHK013, CHK017,
      CHK034, CHK045 and the closing notes;
    - `plan.md`: the summary, Constitution Check row VIII, both unknown-mailbox branches of the runtime
      flow, test order item 5 and the GATE-001 approval gate;
    - `research.md`: R6, R7, the local maildrop and the product-law list;
    - `data-model.md`: `account.creation_proof_kind`, the `account_creation_proof` kinds and creation
      function, the cross-device mailbox race, both halves of the continuation rule and the verification
      lock order;
    - `quickstart.md`: section 1 and the maildrop check in section 10;
    - `contracts/openapi.yaml`: `verifyMagicLink`, `VerifyUnknownMailboxOutcome`, and the money-route
      policy's `targetAcquisitionMissingCredential` ("only provider-confirmed settlement may create its
      account/proof").

    They were found by reading every file of the package for the meaning, then checked with
    `git grep -n -i -E 'account_required|payment-only|payment-qualified|payment-as-account-birth|sole new-account birth|only successful provider-confirmed settlement|only provider-confirmed settlement|account/proof only after settlement|only settled payment|only after successful charge|only after provider-confirmed|never creates an unknown|never invokes account birth|MUST NOT create an account|cannot create an account|onboarding remains blocked|verified.login|target-ruled|ruled for target account birth|account birth ruled|forbids new account creation|no account/proof/session|neither verifier may create' -- specs/007-identity-magic-link/ ':!specs/007-identity-magic-link/tools'`.
    A match with no pointer of its own is one of three kinds. It sits in a passage whose pointer names it
    (FR-014's clauses, the story and Independent Test of User Story 2, the end of R7, and the 202 response
    of `verifyMagicLink`). It only restates what follows from the two unknown-mailbox branches: no
    continuation cookie, header or link (`x-continuation-authority-contract` and
    `verificationHandoff` in `contracts/openapi.yaml`, the continuation carrier in `data-model.md` and
    section 7 of `quickstart.md`); those fall with the branches. Or it does not state the reading: current
    code described as current ("any verified-login account" in R15), or the account-created event named
    for the payment that creates an account in the paid flow (`account-created-source-event.schema.json`),
    which says nothing about whether another way exists.
- **GATE-002 — Cross-device verification (blocking)**: Research flow (i) promises a cross-device
  one-time code, but Feature 007's executable contract is link-only. For this feature choose same-browser
  request binding or informed cross-device link confirmation. Numeric-code confirmation is deferred to a
  separate feature with its complete credential/attempt/delivery/API/UI/security contract. Both options retain the
  scanner-safe explicit confirmation and target-mailbox/cancel rule. If same-browser binding ships,
  also choose `reuse-live-binding` or `newest-request-wins` exactly as FR-014 defines, including request-
  cookie clear/retain behavior, sibling token/mail supersession, and reverse provider-delivery outcome;
  no implementation may silently pick one.
  - **Still open — not ruled**: no ruling in D77–D100 addresses cross-device confirmation, same-browser request binding, or the `reuse-live-binding` versus `newest-request-wins` choice.
- **GATE-003 — Guest-money cutover (future posture ruled; legacy disposition still blocking)**: New
  unowned guest domain/ledger/provider effects are forbidden. A signed-out acquisition may create only a
  bounded e-mail/legal/payment continuation; existing mailbox means no charge and login continuation,
  successful new-mailbox payment creates the account before the owned action executes. Choose whether pre-flag guest
  listings/profiles, bids, standing rounds/winners, rank claims, slots, unresolved confirm/dispute,
  and related ledger/outbox effects are prohibited by a zero-exposure gate, mapped through explicit
  proof, allowed to complete in a compatibility window, or cancelled/refunded. The ruling MUST cover
  every non-zero route-inventory exposure class; no agent may infer ownership.
  - **Partially resolved by the payment-creates-the-account ruling (it has no D-number)**: every charge ends with an account, so no new unowned guest domain/ledger/provider effect may be created (the future posture stated above is confirmed). **Still open — not ruled**: the disposition of pre-flag guest listings, bids, rounds, rank claims, slots, unresolved confirm/dispute state and their ledger/outbox effects (zero-exposure gate / explicit-proof mapping / compatibility window / cancel-and-refund).
- **GATE-004 — E-mail alias and legacy-address policy**: Keep trim+case normalization only, or
  explicitly define provider-specific `+`/dot canonicalization. Rule rejected legacy address forms,
  canonical collisions, and compatibility access jointly with GATE-001; no row may be silently
  rewritten/merged and the implementation MUST NOT guess mailbox semantics.
  - **Still open — not ruled**: no ruling in D77–D100 defines alias/dot/plus canonicalisation or legacy-address disposition.
- **GATE-005 — TTL and retention**: Approve or change the provisional 15-minute link; request-binding
  epoch/grant TTL, useful-minimum lifetime, cookie clear/retain policy, and grant-MAC key retention through
  the maximum live binding; web-verification-intent maximum TTL plus seal/decrypt-key retention/ring bound;
  30-day session; admission-scope/event, expired-token, identity-continuation terminal PII,
  identity-continuation action-intent TTL, continuation-resume capability TTL, and revoked-session retention; HPKE and recipient-
  key retention through every live ciphertext reference; credential-ciphertext/local-maildrop redaction/
  purge timing; delivery outbox/attempt audit retention; and credential-bearing pre-redaction backup/
  restore-media retention, purge deadline, destruction method, and evidence method. For hosted Novu/Resend,
  also approve the region; typed runtime-delivery versus audit-controller role identities and exact
  capabilities; request deadline; minimum useful post-acceptance lifetime; maximum same-attempt HTTP
  invocation count; exact backoff schedule; reconciliation and derived attempt horizons; API request,
  idempotency, subscriber, transaction, notification, message/content, and activity-event retention;
  plus per-object deletion anchor/maximum/mode/evidence, proof profile, verifier kind/identity, and
  strict provider-deletion proof. Provider limits that cannot meet the approved bound
  block launch rather than silently widening it.
  - **Partially resolved by D97 §1 and D99 §1**: any account holding a D82 capability scope requires a TOTP second factor plus a shorter session TTL; the TOTP seed is encrypted at rest with a key held outside the database; recovery codes are shown exactly once, stored only as hashes and kept off-system (owner's password manager plus paper); enrolment does not complete until the codes are acknowledged, and no scope takes effect before enrolment. **Partially resolved by D78 §6 / D87 / D81 / D109**: appeal evidence is URLs-as-given, free text and dispute evidence files, which are purged 180 days after resolution (the ruled number; counsel reviews it); evidence retention is a sentence in the Privacy Policy that rides with counsel. **Still open — not ruled**: every other value listed here — the 15-minute link, request-binding/grant TTLs, the 30-day session, outbox/attempt-audit retention, HPKE/recipient-key retention, credential redaction/purge timing, backup-media retention, the hosted Novu/Resend region and its per-object deletion proof.
- **GATE-006 — Quota values and source trust**: Product research proposes three resends/hour per
  address and per IP; current code uses five/15 minutes per address only. Approve address/source/
  provider values, trusted proxy CIDRs, the single accepted forwarded-header grammar, strict
  right-to-left chain rule, malformed/multiple-header behavior, IPv4-mapped normalization, and IPv6
  per-address versus prefix length. If no trustworthy source can be resolved, issuance fails closed.
  - **Still open — not ruled**: the payment-creates-the-account ruling (it has no D-number) requires rate limits and a constant-time response on the pre-charge mailbox-existence check, but sets no address/source/provider values, trusted-proxy CIDRs or forwarded-header grammar. **Attribution correction**: the ruling's words are *"Add rate limits and all required protections"* — rate limits come from the ruling; the **constant-time response** is SPEC's recorded default mitigation (2) for the existence oracle (recorded with the payment-creates-the-account ruling), which may be overruled, not ruling text.
- **GATE-007 — Handle allocation and grammar**: Resolve first-payment allocation/soft holds versus
  the current free post-login claim, final start/end grammar (including trailing hyphen), protected/
  reserved names, seller eligibility, and allocation-time soft-hold expiry/release. Also rule whether each existing
  free handle is grandfathered, evidence-qualified, held in a compatibility state, or placed into an
  staff-reviewed dispute path. No existing handle is silently revoked, transferred, or treated as paid.
  Post-allocation reclaim, transfer, or rotation is not implemented by Feature 007 and requires a separate spec.
  - **Partially resolved by D84, D99 §3, D88, D96 §3, D97 §4 and D94**: reserved names are D84's four categories held as a wall, checked after canonicalisation, and per D99 §3 that list governs the root HANDLE namespace only (a separate, shorter tag reserved list under D74 §2.15 is still unwritten); a retired handle is a reason-free public 410 with a distinct audited staff-only release and no inherited identity (D88); staff holding that release capability may also release a reserved slug of category 3 (third-party trademark, with evidence of the right) or 4 (generic high-value term), never categories 1 or 2 (D96 §3, amending D84 §b); confusable handles (hyphen stripping, digit-for-letter folding, Unicode TR39 skeletons) are refused at claim time by one Rust-side check against both the reserved list and existing handles, with the staff release as the false-positive escape hatch (D97 §4); premium-handle auctions are the scarce mechanic, [SOON] (D94). **Still open — not ruled**: first-payment allocation versus the current free post-login claim, soft-hold lifetime/expiry, the final start/end grammar (trailing hyphen), and whether existing free handles are grandfathered, evidence-qualified, held or disputed.

## Assumptions and Out of Scope

- `docker compose up` remains app plus Postgres: a built-in private local maildrop makes human login-link
  issuance/retrieval usable without another service. Pure-login verification for a fresh unknown mailbox
  consumes only its token and returns `account_required`; a separate signed-out acquisition may create one
  frozen-intent continuation but still requires the ruled Features 009/010/012 payment/legal onboarding
  before that mailbox can have an account/session. Feature 007 proves session consume only for an explicitly
  eligible account. The maildrop is rejected on public/non-loopback deployments, where mail
  remains asynchronous through the outbox/notifier boundary and D13 hosted Novu/Resend is the
  Ever Now-hosted production launch dependency.
  - **Note (D105)**: "Pure-login verification for a fresh unknown mailbox consumes only its
    token and returns `account_required`", and "before that mailbox can have an account/session", rest on
    the reading D105 binding constraint 1 flags; see the D105 note beside FR-014. Whether a sign-in link
    may create an account is **OPEN**, so neither is an assumption to build on until it is decided.
- D12's agent API keys, capability scopes/certificates, social OAuth, passkeys, numeric-code login,
  account recovery beyond mailbox proof, e-mail change, handle reclaim/transfer/rotation, and staff RBAC
  are separate specs.
- This package specifies identity/auth correctness. It does not authorize production activation,
  enter payment-card data, or invent ownership for pre-existing guest money state.
- Current implementation and test names are evidence inputs, not proof that a requirement is done.
  `tasks.md` is the implementation/verification ledger and remains unchecked until fresh evidence
  on the exact final commit satisfies each task.

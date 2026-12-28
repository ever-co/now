# Quickstart: Implement and Verify Feature 007 Safely

This is a verification runbook, not a claim that the feature is complete. Run commands from the
repository root on the exact candidate commit. Use a disposable/synthetic PostgreSQL database and
synthetic `example.test` addresses. Never print a raw link/session token or use a personal/real-user
mailbox/card. The selected-adapter staging proof uses only an operator-controlled synthetic inbox.

## 1. Resolve the approval gates

Record GATE-001..007 in the decision log, then update `spec.md`, `data-model.md`, the OpenAPI
contract, and dependent tasks together. The payment-creates-the-account ruling already fixes payment-only account birth
and neutral e-mail-bound signed-out continuations; do not implement the remaining legacy/handle behavior
while its ruling is open.

At minimum, these must be selected:

- account birth (settled): successful provider-confirmed payment only; magic-link verification never
  creates an unknown account;
  - **Note (D105)**: "(settled)", "only", "magic-link verification never creates an unknown
    account" and, above, "already fixes payment-only account birth" are SPEC's reading, not the ruling's words, which say an account is created after payment (D105 binding constraint 1). Whether a sign-in
    link may create an account is **OPEN**; see the D105 note beside `spec.md` FR-014.
- pre-feature account/session/handle access: explicit evidence, grandfather decision, or restriction;
- same-browser-bound link or informed cross-device link for Feature 007, plus the
  exact multiple-request lifecycle for a same-browser link;
- every existing guest listing/profile/bid/round/winner/claim/slot/ledger/outbox disposition at cutover;
  future signed-out initiation creates only a bounded neutral login/payment continuation;
- e-mail alias normalization plus rejected legacy-address/collision compatibility;
- GATE-005's complete fixed-path signed retention-policy field set: link/request-binding-grant/web-
  intent/session/admission/token/identity-continuation-terminal-PII/action-intent/continuation-resume-
  capability/ciphertext/maildrop/outbox/attempt durations; binding/web-intent/continuation-envelope/HPKE/
  recipient key horizons and ring rules; credential-bearing backup-media maximum age plus destruction,
  evidence, and verifier kind/identity; provider region/environment and distinct role fingerprints;
  request deadline/count/backoff/reconciliation/derived horizon; and every provider request/idempotency/
  subscriber/transaction/notification/message-content/activity-event retention and per-class expiry
  anchor/maximum/deletion mode/evidence method plus strict proof/verifier;
- address/source/provider quotas plus exact trusted proxy/header/IPv4/IPv6-prefix policy;
- handle allocation/payment/hold policy, final grammar/reserved registry, and legacy-handle disposition.

## 2. Prepare a dedicated database

Before any migration/cutover against a non-synthetic environment, invoke the real runner only as
`ever-now-migrate --evidence <absolute-path>`. It MUST validate the RFC-8785 canonical, owner-Ed25519-signed
`ever-now-migration-evidence-v1` before its global lock or first DDL/role/data mutation. Validate the exact
`contracts/migration-evidence.schema.json`, adjacent
`contracts/migration-evidence-signature.schema.json` envelope, and fixed-path
`contracts/migration-owner-trust.schema.json`-shaped trust store under the Artifact rules in
`data-model.md`: canonical raw UTF-8, no duplicate/unknown/missing/ill-typed members, exact encodings/sizes/
UTC-microsecond instants, 24-hour evidence/backup and 30-day rehearsal bounds, compiled root fingerprint/
minimum generation, active non-revoked approval key, append-only store chain/high-water, exact rehearsal
backup-id/destination equality, signed cutover-classification counts, and active GATE-005 policy-bound
media purge deadline. Load that policy only from fixed release path
`/etc/ever-now/ever-now-retention-policy-v1.json`, validate `contracts/retention-policy.schema.json`, approval-key
signature, generation/previous digest, and journal high-water; never accept a caller/evidence override.
Validate each typed rehearsal/source destruction proof against
`contracts/migration-destruction-proof.schema.json`, its fixed proof id/digest/media/policy/method/time
bindings, and the verifier kind/identity pinned by the signed retention policy.
Separately, the provider audit controller validates one canonical
`contracts/provider-deletion-proof.schema.json` artifact for each signed API-request, idempotency,
subscriber, transaction, notification, message-content, and activity-event object class. It requires
exact policy/environment/class/object-digest/anchor/due/mode/evidence/verifier/source/outcome/digest
binding, including byte-equality of every class mode/evidence method to the policy's top-level selected
provider mechanism; equality at due passes, while missing, late, forged, or cross-class proof blocks launch.
After mutation-free preflight, take the global lock, re-read/revalidate files plus DB
time/identity/chain/high-water, recompute the exact inventory digest/counts, then use one transaction to
create or exact-validate only the versioned runner metadata/destruction journal, import the typed rehearsal-
copy destruction receipt, and commit the unique evidence reservation. No application DDL, role, or domain
data write may begin before that transaction commits. Concurrent/replayed/conflicting evidence loses; a
post-reservation crash requires a newly signed evidence id. Self-supplied/replaced/downgraded trust stores
and keys fail.
A recent restorable
backup has been verified at its destination, the exact restore point/id and timestamp are recorded,
and an environment-appropriate restore rehearsal/evidence, named owner, and rollback/forward-recovery
procedure exist. The pre-redaction backup is credential-bearing media: require encryption in transit/
at rest, least-privilege access, no ordinary query/log/artifact projection, GATE-005 retention/purge,
and recorded destruction. Rehearse only in a sender/dev-door-disabled isolated restore with no outbound
network; inject a synthetic secret canary and prove the scanner catches it without content output. Record
only redacted evidence. Record a dry-run inventory count before mutation and recheck the evidence before
cleanup. Disposable CI has no attestation/bypass: its harness-created isolated database exercises the
same globally locked catalog-empty single-use fresh-provenance path as a never-initialized official
install. A boolean/environment/public DB identity/candidate SHA is not an exemption. The exemption ends
on marker consumption or any
user/domain/credential state. This quickstart authorizes no real
data change. Additive preactivation rollback keeps the new feature inactive and preserves the new
schema. Once plaintext credential rows are sealed/redacted or terminally suppressed, erased plaintext
cannot be reconstructed in place: recovery means restore the recorded backup to a sender-disabled/no-
egress isolated database, reconcile and secret-scan forward, repeat the audited cutover, and purge the
media on its approved schedule.

Use one isolated PostgreSQL 17 database with bootstrap, migrator `LOGIN NOINHERIT`, issuer, and
mail-delivery LOGIN roles plus a distinct credential-free `ever_now_auth_owner NOLOGIN`. In official
compose, the persistent manifest carries independent random bootstrap, migrator, issuer, and delivery
password files. Postgres waits for the complete manifest and reads only the bootstrap password. Fixed
role identifiers are compiled constants. A narrowly scoped bootstrap-owned function receives each
password as a bound parameter, validates exact 43-byte base64url alphabet, executes server-side
`format('%L', password)` for the utility `CREATE/ALTER ROLE`, and is immediately revoked/dropped; no
client/shell/SQL string interpolation is permitted. Quote/backslash/metacharacter injection controls must
fail safely even though generated passwords use the restricted alphabet. The migrator must explicitly
`SET ROLE ever_now_auth_owner` for owned DDL. It then loses bootstrap/migrator access before API/mail
runtime; issuer and delivery have no membership in either privileged principal. Each component gets
discrete non-secret `EVER_NOW_DB_HOST/PORT/NAME/USER` settings plus one read-only
`EVER_NOW_DB_PASSWORD_FILE`; the driver reads the password in-process, so no DB URL/password is a secret
environment value, argv, checked-in/default literal, or log. Postgres stays on the internal
compose network; an explicit diagnostic profile may publish it only on loopback. Externally managed
deployments use approved mounted secret files with the same role separation. Supply active HPKE public
seal plus active recipient-digest key to issuer/migration, active plus retained decrypt-only private key
and referenced recipient-digest-key sets to mail-delivery, and exactly the policy head's active admission-
digest key to issuer while idle or active+previous during transition. Validate monotonic immutable ids,
generations, and domain-separated fingerprints; missing/extra/reused/mismatched or attempted K3 projection
fails, and web/mail/migration receive no admission-digest key.
Do not reuse a developer stack
currently running workers or E2E. CI creates separate databases/role sets for both browser postures.
For a genuinely new official compose volume, use the global migration-session API: hold the existing
session advisory lock across every ordered migration set, prove the user catalog empty before feature
DDL, create only the exact runner-owned provenance metadata plus nullable `ever_now_migrations.run_id`, and
record one provenance marker before the first registered migration with a 16-byte OS-CSPRNG run id
encoded as exact 32 lowercase hex, bundle-nonce digest, and exact `ever-now-migration-chain-v1` SHA-256:
zero-separated domain, u32be set count, length-framed schema plus migration count in resolved set order,
then i64be version, length-framed ASCII name, and raw eight-byte decode of the canonical 16-lowercase-hex
FNV-1a checksum in ascending version order. Run shared empty/multi-set, ambiguous-concatenation, reorder,
substitution, invalid framing/hex, and run-id vectors. Tag each per-
migration bookkeeping commit with that run id, and finalize only after the exact pristine chain remains
data/writer-free. Before releasing the lock or starting a writer, consume once to initialize admission
active and payload hpke-required. Every upgrade/ambiguous/forged/replayed/partial-crashed/data-bearing
marker must refuse this shortcut and exercise the full legacy drain/cutover.
On an existing or empty-looking upgrade database, do not run that pre-chain DDL: satisfy the backup gate
first, then let the registered additive migration create/validate the identical schema with null run ids
and full-drain classification.

Verify connection without exposing credentials:

```bash
ever-now-admin bootstrap-db --probe-migration-role --redacted
```

T024 implements this exact one-shot CLI surface; it emits only role/capability booleans—never a URL,
user password, or key—and exits nonzero for missing or excess privilege. Run the privilege integration control: issuer can execute the sealed
insert but cannot read enc/ciphertext; the mail-only worker can use only its delivery view/functions;
the migration role is absent from long-running processes; each wrong/excess role fails readiness.
For every `SECURITY DEFINER` function, prove the exact
`search_path=pg_catalog,ever_now_auth_private,pg_temp` with `pg_temp` last, fully schema-qualified object
references, a non-runtime owner, revoked `PUBLIC` execute, explicit per-role execute grants, and no
schema/table/function creation rights on any runtime role. Test these properties through the actual
upgrade and boot roles, including a hostile temporary object shadowing a referenced name.
Apply candidate migrations through the normal application/migration runner. Never edit the
registered `20260830230000_core_identity.sql`; add a later migration.

## 3. Prove the old race before implementing

Preserve the recorded 64-request reproduction (10 admissions at a configured limit of five) as
historical evidence, but do not make a scheduler-dependent rerun the red gate. Write a deterministic
test-only barrier/hook that pauses every old-path transaction after it observes the pre-insert count
and releases them together; reverting the fix must then over-admit deterministically. After the
correction, run the public two-pool barrier test 100 times and require every run to be exactly five.

Test assertions per run:

```text
HTTP success count == 5
login_token delta == 5
credential mail-outbox delta == 5
all refusal responses share stable neutral 429 schema
Retry-After == max(1, ceil((retry_at - the one post-lock db_now scalar) / 1 second))
```

The test fails setup when PostgreSQL is unavailable. It never returns early as a pass.

## 4. Implement the additive schema and atomic path

Order:

1. Add the legacy-mode admission head/DB insert guard, `login_admission_scope`/
   `login_admission_event`, `guest_write_gate`, credential-payload observe head/enforcement, explicit
   `legacy_unruled` account/handle fields, constraints, cleanup indexes, and protected delivery metadata
   in immutable additive migrations.
2. Add failing migration, paused-legacy-writer activation, mixed capable-policy/digest-key, plaintext-
   writer cutover, legacy account/e-mail/handle inventory, and rolling capability tests.
3. Prove every writer capable, atomically enter DB-owned `draining`, and refuse all issuance for the
   longest legacy/new admission window by DB time; prove a paused legacy insert fails the guard. Then
   enter `active`, record the epoch, and only then claim exact-cap behavior. Implement DB-time
   multi-scope admission: lock/inspect every old/new policy scope/key in deterministic order, require
   both policies to pass, and return the maximum refusing retry instant; only then stage all
   events/token/mail. Reject a second transition until the predecessor retires.
   This drain is mandatory for every upgrade; only the consumed fresh-install provenance path above
   may start directly active/hpke-required.
4. Insert the existing lowercase-hex token hash plus v1 recipient digest/template/expiry AAD fields,
   credential ULID, RFC-9180 `enc` and ciphertext/tag through a seal-only boundary in the same
   transaction; keep the BIGINT outbox PK and replace its NOT NULL body with the fixed redacted
   placeholder; the issuer cannot select/decrypt queued payloads and only the delivery role receives
   active plus retained decrypt-only private unwrap keys.
   Before open/send, delivery canonicalizes `to_email`, recomputes its versioned HMAC with the
   referenced retained digest key, and constant-time compares; tamper/missing-key starts no provider call.
5. Activate `hpke_required`, so old plaintext writers fail closed; seal+replace only still-live valid
   legacy rows under the restricted migration role, terminally suppress/expire/redact all others, and
   prove zero plaintext credential rows before sender/key cutover.
6. Implement a durable delivery lease/attempt journal with a stable logical Novu `transactionId` and
   distinct HTTP-attempt `Idempotency-Key` plus `novu-trigger-json-v1` format version and exact byte
   digest. The serializer emits exact UTF-8 JSON bytes in fixed `name,to{subscriberId,email},payload
   {loginUrl},transactionId` member order, no whitespace/BOM/newline, and the specified retained JSON-
   string escaping. Reconstruct subscriber/transaction ids from persisted fields, e-mail only after
   recipient-HMAC verification, and link only after HPKE validation; constant-time match the digest
   before I/O and quarantine unknown version/mismatch. Retain old serializers while attempts reference
   them. Crash-before-send replays only the
   same attempt key/reconstructed bytes, crash-after-start adopts/reconciles or quarantines `delivery_unknown`, a
   definitive cached Novu error is terminal no-send, and no ambiguous outcome is blind-retried. Fault-
   inject DNS/connect/TLS before writer, partial/full write, timeout/EOF/cancel/proxy 5xx, invalid response,
   409/422/429/5xx/cached error and crash boundaries: proven pre-writer failure retries only the same key/
   body; once any request write may begin, reconcile/replay that key/body or remain unknown, never allocate
   another. 429/5xx is terminal only with provider-authoritative cached/nonacceptance proof.
   Immediately before provider I/O, acquire/re-read the exact shared order: binding (same-browser, if any),
   token hashes, outbox ids, then attempt ids, ascending within each class; recheck supersession, lease, and
   terminal state in that final transaction. Sample `clock_timestamp()` only after waits, require remaining
   lifetime greater than the signed provider deadline plus signed minimum useful post-accept lifetime,
   require locked `provider_invocations_started=n<count`, DB time before the exact signed-derived
   `count*deadline + sum(backoff) + reconciliation` horizon, and any scheduled retry due at exact
   DB outcome time plus `backoff[n-1]`. In that final guard increment to `n+1`, clear retry fields, and
   commit exact attempt `provider_started` before the call. Every external call/replay consumes one
   never-refunded slot; after invocation `k`, schedule `backoff[k-1]` only when `k<count`. Count 1 has an
   empty array and exactly one call; the final invocation reads no backoff element and only reconciles.
   Otherwise expire without starting a call. Reversed
   expiry/supersession barriers prove stale pre-wait state cannot call the provider.
7. Return the normative 200/202/400/401/403/409/422/429/503 JSON plus required headers.
8. Add bounded cleanup and non-PII metrics.

Run focused Rust checks:

```bash
cargo test -p ever-now-auth --test identity -- --nocapture
cargo test -p ever-now-api --test require_auth -- --nocapture
cargo test -p ever-now-api --test http -- --nocapture
```

No output may contain a raw token or full e-mail.

## 5. Validate the contract

Lint the feature contract using the repository-pinned or explicitly version-pinned OpenAPI linter:

```bash
npx --yes @redocly/cli@2.49.0 lint \
  specs/007-identity-magic-link/contracts/openapi.yaml \
  specs/007-identity-magic-link/contracts/openapi-internal.yaml
node specs/007-identity-magic-link/tools/validate-package.mjs
```

Add router contract tests for every documented response and header. A docs-only YAML file that can
drift from the router is not completion. Shared vectors must prove Rust/web/OpenAPI agree on every
`ever-now-email-v1` boundary and that no password route exists.

Configure the API's dedicated internal application listener so only the web-server workload can reach it;
do not register `/v1/auth/binding-grant`, `/v1/auth/inspect`, `/v1/auth/continuation/status`, or
`/v1/auth/continuation/resume` on the public proxy/router. Mount the dedicated 32-byte private-web-caller
key read-only into only those two workloads and send exactly one
`x-ever-now-private-web-caller: v1.<key-id>.<base64url43-secret>` header. Prove public requests receive 404
without forwarding, private missing/malformed/wrong/retired credentials receive identical private/no-store
403 before body parsing, and active -> active+previous -> new-active rotation keeps in-flight calls valid
without id/secret reuse. Include the actual raw private-caller value in the never-printed local scanner
registry; never place it in an environment variable, browser response, console, log, or uploaded artifact.

## 6. Run both browser postures

The CI workflow owns two separately named jobs (or isolated matrix entries):

```text
e2e / compatibility  EVER_NOW_REQUIRE_AUTH=0  dedicated DB
e2e / launch-auth    EVER_NOW_REQUIRE_AUTH=1  dedicated DB, release Rust + production web artifact
```

The parser accepts exact bytes `0` or `1` only. Empty, whitespace, case variants, `true`/`false`, `01`,
and other values fail readiness. Deployed/public processes must set the value; production requires `1`
plus closed guest-gate/epoch agreement. Only exact official local compose may diagnose absent as `0`.

Each helper requires an explicit actor, and a reviewed/versioned per-test actor/posture manifest is
checked alongside the ID baseline:

```text
guest
signed-in buyer(account/session)
signed-in seller(account/session + approved handle proof)
```

The guest fixture is credential-free and asserts that it minted no session, account, or handle;
buyer/seller fixtures are always explicit. Never make `putListing`, `placeClaim`, or `postBid` log in
automatically or provide a default actor. Launch-auth acceptance
must visibly include:

- signed-in seller creates/updates its listing;
- signed-in buyer bids through the real browser cookie/web proxy;
- signed-in seller claims rank and a live-session buyer confirms/disputes its own persisted-buyer slot;
- body-spoofed identities do not win over the session;
- signed-out listing/bid/claim/confirm return the same neutral 202 body/status/timing for existing
  and new mailboxes, create at most one bounded immutable action intent plus mailbox continuation, and give
  the intent immutable DB expiry clipped at creation to the continuation plus exact `unexecuted`,
  `provider_started_or_ambiguous`, `provider_terminal_unapplied`, `applied`, `cancelled`, and `expired`
  classes; cancel/expiry changes only `unexecuted`, while externally started/unapplied work blocks continuation terminalization until
  authoritative reconcile and idempotent apply/compensate. With a linked action intent, prove the same
  live token plus exact binding drives only clean status/idempotent resume through its clipped HttpOnly
  continuation authority and the Feature-010-owned private
  `F010-IDENTITY-CONTINUATION-PORT-v1`, with the exact two operations/three-field input/derived tuple and
  neutral invalid/dead/unlinked behavior and no raw
  intent/provider ids/account/session; then make
  exactly one permitted notification outbox/mail continuation but no payment-provider checkout/charge,
  direct domain, or ledger effect;
- each signed-out acquisition route's exhausted address/source/provider budget returns the same neutral
  429 body, integer DB-derived `Retry-After`, and `Cache-Control: private, no-store` for known/new mailboxes,
  with zero intent/mail/provider/domain/ledger mutation and precedence checked against later domain errors;
- post-purchase dispute is not a continuation lane: signed-out, body-buyer-only, raw-login-token-only,
  verification-intent-only, or continuation-authority-only requests are 401 with zero slot freeze/domain/
  ledger/outbox change; only the live session account matching the persisted slot buyer may proceed;
- malformed/dead credentials get 401 in both postures and never demote to the signed-out continuation;
- equal and different dual credential shapes both get the same 400 with no principal/mutation;
- target v2 makes dispute/refusal 202, seller appeal 202, staff decision 200 only with the exact capability,
  and legacy `/resolve` 410 for every principal with zero domain/money/ledger/outbox/reputation/audit/
  notification mutation; any v1/v2 mixture fails before route activation;
- a machine route/action inventory contains every identity-bearing mutation and rejects any new
  unclassified mutation by default;
- public reads and magic-link request plus explicit confirmation remain reachable.

The launch job does not use `/v1/dev/mail`. It configures the production sender against a separate
loopback/capability-protected synthetic provider sink. Only the test controller may fetch a captured
message in memory; the Ever Now public proxy cannot route to it, and neither sink nor test reporter logs
or uploads the credential.

Both jobs use `forbidOnly: true`, retries zero, and their own reviewed/version-controlled expected-ID
and per-test actor/posture manifests plus digests generated from the exact candidate. Executable
instance cardinality is read from the reviewed manifest after parameterized expansion—not hardcoded. Before either run, load the same versioned deterministic power-law corpus with at least
100,000 profiles, 100,000 rank claims, 100,000 tags, and 100,000 bids. Record its seed/version/digest/
counts/distribution and recheck after explicit auth actor setup so fixtures cannot shrink or semantically
rewrite it. Every qualifying performance run uses that corpus too. Validate executed JSON result objects, not list output: the ID set, actor class, and aggregate
count match exactly; every expected instance has exactly one terminal passed
result; no skipped/fixme/interrupted/flaky/unexpected/empty outcome or root/report error exists; and
loop-defined same-source cases remain distinct. The parser reads cardinality `N` from the manifest and its
known controls require `N/N` pass, `N-1/N` fail, listed-with-zero-results fail, skipped fail, and non-
collapsed loop IDs. Any baseline addition or removal or actor-class change is a reviewed diff. A negative
parser fixture keeps all `N` IDs but changes
one guest test to authenticated and MUST fail. Every secret-bearing child process runs under a local
capture wrapper that suppresses its stdout/stderr from the GitHub Actions console. Candidate posture-
labelled evidence and captured streams remain local until the scanner receives the qualifying run's
never-printed registry of every actual issued/observed token/session/request-binding-grant/web-intent/
continuation-authority/
private-web-caller/full synthetic e-mail plus separate
generated canaries, detects exact bytes without printing/uploading them, distinguishes token-bearing URL/
query/header/JSON/cookie contexts from only schema-qualified named SHA-256 hash fields, and reports zero
findings. One control leaks a generated non-canary run bearer to child stdout/stderr and proves it reaches
neither remote console nor upload.
Only approved clean files move to the upload directory. The `always()` upload contains those approved
reports or a credential-free failure summary and fails if neither exists; contaminated artifacts never
leave the runner.

## 7. Prove deployed-like browser security

Use an HTTPS/proxy-controlled test configuration to assert:

- deployed session is host-only `__Host-ever_now_session` with `Secure`, `HttpOnly`, `SameSite=Lax`,
  `Path=/`, and TTL alignment; only exact loopback HTTP uses unprefixed `ever_now_session`;
- `EVER_NOW_WEB_URL` is an approved HTTPS origin in deployed mode;
- exact official local compose alone accepts `http://localhost[:port]`, `http://127.0.0.1[:port]`, or
  `http://[::1][:port]`; any other HTTP/non-loopback origin fails, and the posture byte plus exact
  canonical web origin are authenticated in both web-intent and HPKE AAD;
- local readiness inspects effective web/API/proxy listeners and Compose publications, rejects wildcard/
  nonloopback/interface binds, and a sibling container/other interface cannot reach them; configured
  localhost URL/DNS alone is not acceptance evidence;
- both Rust and Node consume the same `origin-v1` vector fixture: configured origin must already be
  exact 9..914 ASCII lowercase scheme/DNS plus canonical IPv4 or bracketed RFC-5952 IPv6, with shortest
  nondefault decimal port only and no whitespace/control/percent/userinfo/path/query/fragment/trailing
  DNS dot; default ports, uppercase, leading-zero ports/octet forms, and alternate serializers fail.
  The 914/915 boundary proves the fixed suffix+64-byte token line stays within 998 octets unfurled;
- forwarded scheme/source headers are trusted only from configured proxies;
- auth/private SSR/API responses are `Cache-Control: no-store` or `private, no-store`;
- login request continuation uses a PII-free check-mail URL and generic or server-state-masked copy;
  full e-mail never enters query, history, referrer, or access logs;
- every cookie-authenticated mutation inspects raw headers before body/credential/forwarding: exactly one
  byte-canonical configured `Origin` is required with no Referer/forwarded fallback; missing/null/
  duplicate/folded/malformed is 400 `origin_ambiguous`, canonical foreign is 403 `origin_forbidden`, and
  exact urlencoded no-JS or JSON route content type is required (`text/plain`/multipart/parameters fail
  400 `content_type_invalid`), all private-no-store and zero-mutation;
- token-bearing GET/prefetch is non-mutating, sets `no-referrer`/`no-store`, loads no third party,
  first performs server-only non-mutating inspect, then stores only the exact
  `ever-now-web-intent-aes256gcm-v1` route-restricted HttpOnly intent and redirects from the exact initial
  `/login/verify?token=<lowercase_hex64>` URL to the exact clean `/login/verify` confirmation path;
  round-trip vectors authenticate the clear expiry/binding header plus origin/path/purpose AAD;
- intent absolute expiry is exactly
  `min(inspected_at + configured_intent_max, token_expires_at - ceil(full_round_trip))` from DB-owned
  instants, never `application_now + duration`; non-positive DB intervals fail and cookie `Max-Age`
  is a separate conservative best-effort eviction duration, including under opposing web/client clocks.
  Response transit may leave stale ciphertext physically stored after the DB instant, so eviction is not
  authorization proof and every later use must reject/clear it;
- every clean render and POST re-inspects; current DB `inspected_at >= intent_expires_at` or clear intent
  expiry later than current DB token expiry refuses before consume under any app/client clock;
- malformed/non-canonical/tampered/expired/wrong-origin/wrong-path/wrong-binding envelopes fail closed,
  and K1 remains usable across K1→K2→K3 until its maximum intent expiry without key-id reuse;
- in GATE-002 same-browser mode, the web calls only the private non-mutating binding-grant API, then
  establishes/receives back its opaque HMAC-authenticated DB-time-expiry+32-byte-nonce cookie in a no-JS
  303 round trip before login admission. Deployed HTTPS uses `__Host-ever_now_login_request; Secure; Path=/`,
  loopback HTTP uses `ever_now_login_request; Path=/login`, and only the derived nonce SHA-256 persists on a
  token. Admission authenticates origin/posture/key/expiry, sets token expiry to
  `min(db_now+link_ttl,binding_expires_at)`, and refuses a nonpositive/too-short remainder with no writes.
  No row/token/mail exists if the browser has not echoed the grant; loss before admission commit changes
  nothing and loss after commit leaves it usable. Reuse/newest-wins keep grant/expiry fixed for its
  bounded TTL, while cross-device mode has no cookie/hash;
- deployed confirmation intent uses `__Host-ever_now_login_intent; Secure; Path=/` (required by the
  `__Host-` prefix), while exact loopback HTTP uses `ever_now_login_intent; Path=/login/verify`; the server
  accepts/uses it only on the clean confirmation routes and never treats it as a principal elsewhere;
- when unknown-mailbox verification has a non-null immutable action-intent link, replace the verification
  intent with a purpose-separated continuation envelope carrying the same raw token until exact DB
  `least(linked+signed resume TTL snapshot, token snapshot, continuation snapshot, action-intent snapshot,
  binding snapshot when present)`. The link also binds signed policy id/generation/digest. Verify returns
  only `X-Ever-Now-Continuation-Expires-At-Unix-Us` to the server-side web caller when that mapping exists; web
  strips it, retains exact `{ "status": "continue_payment" }`, seals the already-opened token, and derives
  conservative `Max-Age`. Header absence accompanies pure-login `account_required`, for which no
  continuation/link exists; caller booleans and application-clock
  security expiry are forbidden. Deployed uses `__Host-ever_now_continue; Secure; HttpOnly; SameSite=Lax; Path=/`;
  loopback uses `ever_now_continue; HttpOnly; SameSite=Lax; Path=/login/continue`; pure login issues none;
- clean scanner-safe `GET /login/continue` calls private status, and exact empty-form same-origin
  `POST /login/continue` calls private resume. Same-browser requires the current matching grant; cross-
  device forbids it. Require only `continue_payment|processing|completed|unavailable`, one neutral
  unavailable oracle/clear, idempotent delegation only through the still-blocking private Feature 010
  continuation port (current T075 is forbidden), no account/session mint, no raw
  intent/provider id, and no e-mail/account/operator/private-caller substitution. Feature 011's public
  `resumeActionContinuation` remains authenticated-current-principal only; mailbox flow has no public
  continuation-id, caller idempotency key, raw-token/grant JSON, or legal-challenge request branch;
- before framework cookie/header parsing, duplicate equal/different/folded credential headers or target
  cookies (posture session, request, intent, or continuation authority), a session cookie plus either credential header, or both
  headers fail 400 before lookup/forwarding/mutation; the edge never strips/merges/overwrites one;
  single malformed credentials are 401/neutral as specified, and cookie-toss order permutations run;
- the clean no-store confirmation visibly names the canonical target mailbox and explicit
  continue/cancel; forwarded-link cancel and GATE-002 binding behavior create no session;
- the confirmation HTML/history/referrer/proxy/application logs contain no token, and only its
  explicit same-origin POST consumes it;
- a live different-account session cannot be silently replaced; same-account confirmation rotates
  old→new atomically, dead cookies are cleared as a credential-establishment exception, and
  sign-out-then-confirm proceeds only after confirmed DB revocation; logout 503 retains the exact host-
  only HttpOnly session cookie for same-bearer retry, clears intent, reports unconfirmed, and cannot
  consume/switch/mint; only confirmed revocation clears the session cookie, so failure cannot become a
  false missing-session success;
- equal or different bearer and forwarded-session credentials are rejected;
- revoke/expiry versus protected-money-write barrier tests prove one DB transaction linearizes both;
- API non-loopback/deployed mode fails boot with dev mail enabled;
- the production image and public web proxy cannot serve `/v1/dev/mail`, even if an environment
  variable is set accidentally.

## 8. Prove scale and cleanup

Seed at least one million expired auth/admission rows plus live boundary rows. Capture the exact
query plan without PII:

```sql
EXPLAIN (ANALYZE, BUFFERS, FORMAT JSON)
-- the synthetic admission lookup/update used by the implementation
;
```

Acceptance:

- current scope/index access only; no historical `login_token` sequential scan;
- work bounded by configured active scope limits;
- mixed policy/digest-key replicas cannot reset a budget; incapable writers fail readiness, the one
  old/new transition evaluates and records under both policies, and `A→B→attempted C` plus
  `K1→K2→attempted K3` fail until retirement;
- a 1,000-concurrent distinct-address/source burst with provider/global protection records DB
  lock-wait and endpoint p50/p95/p99, throughput, timeouts, and errors against the declared capacity budget;
- cleanup batches are bounded, restartable, and idempotent;
- rows at exact live/expiry boundaries survive or expire according to DB time;
- live `delivery_unknown` survives retry cleanup, then at DB token expiry becomes redacted terminal
  `expired`/`unknown_at_expiry`; its non-content attempt fact survives until the separate audit bound;
- cleanup lag/failure and admission/mail metrics exist without raw keys.

## 9. Audit launch cutover

Do not audit while compatible guest writers remain open. The cutover sequence is:

1. inventory every API and timer/auction-close/settlement/retry/outbox worker that can derive a guest
   money effect; prove each reports and transactionally enforces the required guest-gate capability;
2. close/increment `guest_write_gate` in PostgreSQL and record DB epoch/time plus code/schema/config SHA;
3. pause new work acquisition, drain/classify in-flight requests plus every pre-epoch background
   derivation/lease, and run close-versus-effect barriers including a worker paused after acquisition:
   each effect is pre-epoch and included/terminal, or refused, never post-audit;
4. run `GuestMoneyExposure` against the now-stable state and record counts/snapshot evidence;
5. if any exposure is non-zero, stop until GATE-003's disposition is implemented and verified;
6. roll only launch-posture processes, prove no compatible old writer remains, and keep the gate closed.

No string/e-mail matching is ownership proof. Rollback keeps the gate closed unless reopening guest money writes is explicitly authorized after a new audit.

This repository currently has no production Ever Now deployment; that is a present observation, not a
reason to omit the future activation gate.

## 10. Prove one-command self-host delivery and eligible-account login

Run this acceptance on Linux, or WSL2 with both secret and maildrop roots on its Linux filesystem.
Native Windows/Docker Desktop bind mounts are client/test-runner only and do not prove POSIX owner/
0700/0600/no-follow isolation unless a separate Windows ACL-safe contract and tests are added.

Start the documented compose stack with only the app and Postgres. Before login issuance, prove the
app entrypoint atomically bootstraps one persistent `local-secrets-v1` host bundle containing admission,
request-binding-grant HMAC, private-web-caller, X25519 HPKE, recipient-HMAC, and AES-256 intent keys,
exact `installation-nonce.b64u` containing one
32-byte OS-CSPRNG nonce as 43 canonical base64url-without-padding bytes, plus independent 32-byte/base64url43 PostgreSQL
  bootstrap, migrator, issuer, and delivery password files with installation-scoped immutable ids
`local-v1-{admission,binding,private-caller,hpke,recipient,intent}-1`,
`local-v1-installation-nonce-1`, and
`local-v1-db-{bootstrap,migration,issuer,delivery}-1`. Serialize bootstrap with a persistent validated
no-follow 0600 regular lock file held by a kernel-released advisory `flock`/OFD lock, never PID/time/path
deletion; losers wait only a bounded interval, then recheck manifest/temp/DB state under the lock.
Require one 0700 root, 0600 files, create-new/no-follow creator election, file/directory fsync, and manifest-last atomic no-replace publication using
`renameat2(..., RENAME_NOREPLACE)` or the exact safe same-filesystem link/unlink equivalent. Use one
deterministic temp basename per final purpose/generation. If fallback crashes after final link/before
temp unlink, restart under the advisory lock requires same inode/hash, unlinks only that temp link,
fsyncs the directory, and adopts final; repeated crashes never mint more temp names. `EEXIST`
adopts only an exact no-follow owner/mode/length/hash match; last-moment collision tests prove no overwrite.
The manifest records exact regular-
file names/purposes/types/lengths/SHA-256 for all crypto keys/nonce/43-byte DB password files and re-derived
X25519 public/private consistency. Derive exact 32-byte `bundle_nonce_digest` as
`SHA-256(ASCII("ever-now-local-installation-v1") || 0x00 || decoded_nonce32)` for DB provenance/transition binding.
Postgres waits for the manifest, consumes only its bootstrap file,
  and remains internal-network-only; one-shot bootstrap creates a migrator `LOGIN NOINHERIT`,
  credential-free object owner `NOLOGIN`, issuer, and delivery with the fixed-identifier temporary
  bootstrap function/bound-password/server-side-quoting mechanism above. The owner owns
  the auth schemas/functions and only touched public `account`, `login_token`, `session`, `mail_outbox`
  tables plus their sequences/indexes/constraints, never unrelated money/domain objects; migrations
  explicitly `SET ROLE` to the owner, then bootstrap/migrator files become unreadable to runtime. Reject default `ever_now`
credentials, nonloopback publication, wrong-role connection, or secret URL/password env/argv/log.
Require OS-enforced distinct non-root UIDs
  with read-only mount/ACL projections to issuer, delivery, one-shot migration, and web, no DAC bypass, plus
negative forbidden-key reads. Simultaneous first starts
must converge on one complete bundle; restart reuses it and existing mail remains decryptable. Crash/
partial/lost/replaced/wrong-owner/wrong-mode/symlink state must fail rather than regenerate. Public/
nonloopback deployments must refuse automatic bootstrap and require approved external secret files.
Only pre-manifest known temp debris with a proven zero-credential database may be cleaned/retried;
manifest-present loss/mismatch or no-manifest after credential state requires explicit recovery.
Then exercise long-lived rotation rather than treating generation 1 as a permanent one-slot bundle.
The rotation controller must acquire the same crash-safe filesystem advisory lock and then lock/record one DB `local_keyring_transition` with a monotonic generation,
exact prior heads, candidate ids/fingerprints, expected manifest digest, and ring-bound decision before
publishing any candidate. Publish append-only create-new/no-follow key files plus immutable generation
manifest last with the same no-replace/fsync contract; never rewrite the base manifest/key. Prove all
affected issuer/web/delivery processes load and report the candidate plus retained set before one DB
transaction changes the relevant active/previous/retained heads. Kill before/after lock acquisition and
every temp/file/manifest/DB prepare/activation/process-restart boundary: the old heads remain authoritative
before activation, exact prepared files resume without regeneration, and missing newly active material
fails readiness after activation. Prove admission rejects K3 until its K1 bridge retires; intent/HPKE/
recipient rings retain every live K1 within bounds; ring-full, id reuse, unmanifested extra, overwrite,
and premature retirement fail. Pre-activation rollback abandons only the candidate; post-activation
rollback is another journaled transition retaining referenced keys. GATE-005 purge occurs only after
the DB horizon/maximum intent expiry, zero live references, and an append-only tombstone/audit record.
Prove the bundle installation nonce digest and expected migration-chain digest match the single-use DB
installation-provenance marker, that one global locked migration session consumes it before any writer
starts, and that a restart cannot recreate/reuse a partial or consumed marker.
Add controls where an existing/empty-looking upgraded DB, a forged marker, any prior row/heartbeat, or
marker/nonce mismatch all take the full drain path and cannot issue early.
For an existing official volume initialized with the legacy admin credential, first satisfy the
non-synthetic backup/rehearsal/restore-point gate and pause every writer. Project the current admin
secret only through an explicit one-time 0600 local/approved-external import file to bootstrap; never
an environment value, argument, or log. Prove a wrong/missing import stops before mutation. Under the
global migration lock, use the legacy authority to create the generated-password roles plus NOLOGIN
  owner, transfer/assert that exact touched-object ownership while preserving runtime grants, and record
  prior owners plus a secret-free pending transition. Before demoting the
preserved legacy role to `NOLOGIN`, require a second connection using the generated bootstrap password
to verify the new authority. From that generated session, revoke every membership path to the legacy
role, terminate every backend matching its stable role OID/session-user in `pg_stat_activity` (including
the import session), and requery to zero. Prove `max_prepared_transactions=0` or enumerate/refuse/resolve
every `pg_prepared_xacts` entry attributable to legacy/admin/runtime writers or predating the drain, then
repeat both inventories immediately before `hpke_required`; a survivor/reappearance blocks runtime. Record completion,
unmount the import from every container, and run the
full drain/cutover; this volume is never eligible for the pristine-install shortcut. The recorded
preactivation rollback plan may re-enable the legacy role through generated bootstrap authority.
With no Novu/Resend credentials,
request a synthetic login and prove the built-in maildrop first journals deterministic file bytes/hash,
including `ever-now-maildrop-eml-v1` format, final basename, and one deterministic per-attempt temp basename.
Its exact CRLF-only no-fold/no-extra grammar
is static From, HMAC-verified To, exact subject, credential-ULID Message-ID, MIME-Version, text/plain
UTF-8, 7bit, blank line, sole HPKE-validated canonical link, final CRLF. Retain the serializer across
deploys; after restart reconstruct from persisted id+verified recipient+validated link, constant-time
match the digest, and quarantine unknown version/byte drift without a second plaintext body copy. It
then uses preferred `O_TMPFILE` or that one no-follow/exclusive mode-0600 temp, file fsync, final locked
binding(if any)→token→outbox→attempt recheck, sorted within each class, with post-wait DB time and committed
local `provider_started`, atomic
no-replace publication, and directory fsync to create exactly one `<credential_ulid>.eml` beneath the dedicated owner/mode-0700 host-mounted
directory. The official compose mounts it into no other container. Kill the worker after rename but
before DB receipt and prove restart adopts only the exact expected owner/mode/hash file; mismatch,
symlink, and collision quarantine without overwrite or a second credential file. A barrier creates the
final immediately before publish and proves the contender cannot replace it; `EEXIST` adopts only an
exact no-follow owner/mode/constant-time-hash match. Inject slow fsync across token expiry and prove only
the journaled temp is unlinked/dir-fsynced with no publish. Repeated pre-publish crashes leave at most the
final plus one known temp; link/unlink fallback crash after final link requires same inode/hash, exact-temp
unlink+dir-fsync, and final adoption, while mismatch quarantines.
Read it only as the host operator and prove the exact link can be inspected. On a fresh unknown-mailbox
database, a pure-login explicit confirmation MUST consume only its token and return private
`account_required` with zero continuation/action/account/proof/session/provider/domain/ledger effect. A
separate signed-out acquisition fixture must atomically create one frozen-intent continuation before mail
and then return `continue_payment` without account/proof/session. Separately, an isolated acceptance fixture
with an explicitly pre-seeded synthetic eligible account and real typed creation-proof shape may complete
the session consume to test Feature 007. Fresh self-host onboarding remains blocked until Features
009/010/012 supply the provider-settled legal/payment flow; no fake production account birth or card entry
is permitted. Then prove GATE-005 expiry/redaction cleanup.
Prove the filename, stdout/container logs, proxy, browser, screenshots, and approved artifacts contain
no recipient or token. Wrong owner/mode, symlink/path traversal, pre-existing collision, public/
non-loopback posture, missing mount, and cross-container access fail readiness without emitting the
credential. This local adapter is not an alternative hosted production e-mail provider.

**Note (D105)**: the pure-login check in the paragraph above (a fresh unknown mailbox's
confirmation returns `account_required` with zero account and session) tests the reading D105 binding
constraint 1 flags, and so do the acquisition fixture's "`continue_payment` without account/proof/session"
and "Fresh self-host onboarding remains blocked until Features 009/010/012 supply the provider-settled
legal/payment flow". Whether a sign-in link may create an account is **OPEN**, so those
checks wait for the ruling; see the D105 note beside `spec.md` FR-014.

## 11. Prove hosted Novu with Resend

Keep the private provider sink as the deterministic CI gate. Separately, with credentials supplied
through the approved secret mechanism, run `ever-now-plugin-notifications-novu` against hosted Novu and
an operator-controlled synthetic inbox. Before issuance, the isolated harness pre-seeds that exact mailbox
as an eligible synthetic account with the real typed creation-proof shape and asserts zero live payment,
card, or provider operation; this fixture cannot be used as production account birth. Prove the exact `auth-magic-link-v1` workflow has only one
critical/non-suppressible e-mail step—no digest, delay, preferences, unsubscribe, in-app, push, chat,
or webhook—and resolves the active primary e-mail integration as `providerId=resend`. Use a dedicated
Novu auth environment with no outbound-webhook integration (or a tested provider-supported exact
workflow exclusion), active Resend `click_tracking=false` and `open_tracking=false`, no external
template image/font/script/style assets, and only the signed inbound Resend activity webhook with
non-engagement sent/delivered/delayed/bounced/rejected/complaint states. Prove the selected Novu region/
environment/workflow/integration fingerprints, API idempotency enablement, 24-hour response-cache
horizon, billing-tier transaction-id retention, now.ever.co SPF/DKIM authentication, and domain warm-up
are compatible with the configured attempt/link horizons. Authenticate Novu only as `Authorization: ApiKey <NOVU_SECRET_KEY>` from approved secret
plumbing; never echo it, and fail readiness for any other auth method because idempotency would not
apply. A direct Resend path fails the architecture test.

Use a fresh opaque per-credential subscriber id plus the current canonical destination, and prove the
actual Novu message recipient HMAC matches the local persisted recipient digest so a stale subscriber
cannot redirect the eligible-account login credential. Keep one stable logical `transactionId` while each HTTP
attempt has its own `Idempotency-Key`, persisted `novu-trigger-json-v1` version, and immutable exact-byte
digest. Reconstruct the fixed-order/escaping request from persisted ids plus HMAC-verified recipient and
HPKE-validated link, compare its digest before I/O, and retain the original serializer across deploys.
Ambiguous/in-progress replay reuses that exact attempt key/body; cross-version byte drift or same-
attempt-key/different-body 422 fails, cached success sends once,
and a cached definitive error terminates that credential without a second attempt key. Authoritative
transaction/message lookup and normalized Resend status have deterministic transitions. Record only
exact candidate SHA, adapter/version/config fingerprint without secrets,
transaction/message ids or their hashes, status/provider id, DB state/time, inbox arrival count/time,
and the scanner's zero-finding result. The replay control asserts echoed `Idempotency-Key`,
`Idempotency-Replay: true`, and exactly one workflow run without recording the key. Do not query
Activity Feed payload/content for evidence or echo environment values, recipient, message content, or
bearer links. A separate secret-isolated staging controller may read the single owner-controlled inbox
message only in memory: render it in a browser, require exact subject plus exactly one canonical
unrewritten approved-origin link and zero tracking/external-resource request, drive
that link through the production web artifact's inspect→clean `/login/verify` confirmation→consume
journey before DB expiry, then discard it. The evidence collector receives only redacted outcome and
provider/DB/browser times. Acceptance is exactly one still-live inbox arrival, one completed login, and
one reconciled/adopted receipt; duplicate, expired, missing, blank/broken/wrong-origin, misaddressed, suppressed,
or ambiguous delivery fails launch. Verify GATE-005-approved Novu/Resend access, region, retention,
subscriber/message/request deletion, and purge behavior. For every exercised provider object validate the
strict `ever-now-provider-deletion-proof-v1` receipt: signed policy/environment/class/id digest, exact expiry
anchor and due time, mode/method, authenticated controller/verifier source, redacted success status, and
`effective_deletion_at <= due_at <= observed_at`. Missing, late, aggregate-config-only, mismatched, or
conflicting proof fails launch. No payment-card entry is part of this proof.

## 12. Final exact-SHA gate

```bash
bash tools/preflight.sh
git diff --check
git status --short
```

Then require terminal CI on the exact candidate SHA:

- gates green;
- both full E2E postures exactly match reviewed/versioned ID plus per-test actor/posture baselines from
  executed results, with one terminal pass per ID, exact actor class, and zero skips/empty results/root
  errors; list/report self-shrinkage and guest→authenticated semantic drift are rejected;
- release binary boot proven in launch posture;
- scale/cleanup evidence passed locally, scanned clean, and only then copied into the approved upload directory;
- transactional guest-close epoch plus stable exposure evidence passed the same pre-upload scan gate;
- production delivery proves idempotent success, reconciliation, `delivery_unknown`, near-expiry
  pre-send refusal, retained-key rotation, and exactly-one selected-adapter staging arrival;
- every secret-bearing child has console-suppressed local stdout/stderr capture; the exact secret/PII
  scanner receives the never-printed registry of every actual qualifying-run token/session/request-
  binding-grant/web-intent/continuation-authority/private-web-caller/e-mail plus
  separate canaries, detects exact bytes and token-bearing contexts while allowing only named hash fields,
  reporting only non-zero class/count without printing/uploading values, then finds zero in candidate
  captured streams, artifacts, URLs, referrers, history, and access logs before any approved evidence upload; on failure,
  only a credential-free summary uploads and contaminated files remain local;
- dependency/license and one-command self-host checks prove app+Postgres plus its private built-in
  maildrop is sufficient for credential issuance/retrieval with no stdout/public credential exposure;
  session consume uses only an explicit eligible-account fixture, while fresh paid/legal onboarding remains
  a Features 009/010/012 blocker;
- spec/task/checklist/roadmap/architecture/API/E2E docs reconciled;
- all approval gates either resolved or the dependent feature remains explicitly not release-ready.

The final release artifact is not `target/feature007-evidence/*.json`. Compose Feature 008 at the sole path
`evidence/007-identity-magic-link/<source-sha>/feature-evidence.json`, with sibling requirement trace, exact
`apps/web/e2e/expected-ids.launch.json` test manifest, corpus/state/deployment evidence, reports, and
`checksums.sha256`. The launch manifest contains six distinct post-capture lifecycle IDs for bid, rank claim,
listing, floor, pause, and slot confirm. Run the Feature 008 canonical schema validator and exact-success
aggregate; prove wrong SHA/schema, zero/selected-executed mismatch, failed, skipped, cancelled, timed-out,
absent, pending, retried, missing-report, and omitted-route fixtures all fail before accepting the positive.
The validator applies all 14 JSON-pointer cases in
`contracts/examples/feature008-evidence-composition.mutations.json` to the valid base; outcome labels alone
are not evidence that a known-bad input was actually rejected.

Also validate `contracts/handle-retirement-policy.schema.json` and the route-inventory fixtures. The positive
D88 policy is reason-free 410, blocked retired release pending the distinct audited Feature 011 capability,
unauthorized reserved release, and an empty reissue-inheritance set; the invented-release fixture must fail.
For D87 and D109, both refusal and appeal declare no creation evidence and `evidence_uploads=false`; later
evidence is normalized links/free text, and seller appeal evidence files arrive only as Feature 027 upload ids.
The upload-capable (byte-carrying) route fixture must fail before any route/effect proof can pass.

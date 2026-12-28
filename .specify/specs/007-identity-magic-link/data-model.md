# Data Model: Identity, Admission, Sessions, and Launch Cutover

**Status**: Design draft; fields affected by GATE-001..007 remain conditional

## Design Rules

1. PostgreSQL time owns admission, token/session creation, expiry, consume, and retry instants.
2. A login request consumes every applicable admission scope, writes one token, and writes one mail
   fact in one transaction or writes nothing.
3. Active admission work is bounded by the configured limit for its scopes, not total history.
4. Raw bearer values are never stored in token/session tables. The one unavoidable login link in
   the delivery queue is classified credential material, sealed with exact `hpke-rfc9180-v1`,
   access-restricted, and redacted/purged after send or expiry.
5. Existing registered migrations are immutable. Every change below is a new additive migration.
6. No migration infers an account/payment/handle or guest-money owner from a display string or e-mail guess.

## Entity: `account` *(existing, conditional additions)*

| Field | Type | Rules |
|---|---|---|
| `id` | text/ULID | Primary key; stable identity used by sessions and money ownership |
| `email` | text | Target invariant for eligible/resolved accounts: normalized proven mailbox; unique; never a metric label. Pre-feature `legacy_unruled` bytes are inventory, not proof or canonical eligibility, until GATE-001/004 disposition |
| `handle` | text nullable | Unique; at most one per account; grammar/purchase eligibility follow GATE-007 |
| `created_at` | timestamptz | Database time |
| `creation_proof_kind` | enum/text | Target writers use `legacy_grandfathered` or `payment`; `legacy_unruled` is migration-only. `verified_login` remains a reserved historical parser value but the ruling forbids new account creation with it |
| `creation_proof_ref` | text nullable | With account id/kind, composite FK `(creation_proof_ref,id,creation_proof_kind) REFERENCES account_creation_proof(id,account_id,kind) DEFERRABLE INITIALLY DEFERRED`; null only for `legacy_unruled` rows |
| `handle_allocation_kind` | enum/text nullable | `legacy_unruled`, `legacy_grandfathered`, `qualified`, or `soft_hold`; GATE-007-controlled and null when no handle |
| `handle_allocation_ref` | text nullable | With account id/kind/handle, deferred composite FK to typed `handle_allocation_proof`; never arbitrary text or inferred from e-mail/display |

**Note (D105)**: `creation_proof_kind`'s "the ruling forbids new account creation with
it" is SPEC's reading, not the ruling's words, which say an account is created
after payment and do not say a sign-in link may not create one (D105 binding constraint 1). `verify_login`
creates the account on first login. Whether a sign-in link may create an account is
**OPEN**, so no ruling forbids `verified_login` yet; see the D105 notes beside
`spec.md` FR-014 and FR-023.

**Invariants**:

- `UNIQUE(email)`, `UNIQUE(handle)` where non-null.
- `CHECK ((creation_proof_kind = 'legacy_unruled') = (creation_proof_ref IS NULL))`; proof rows expose
  `UNIQUE(id,account_id,kind)` as the composite-FK target, so account and proof kind cannot cross.
- Handle checks are exact: no handle requires both allocation fields null; a handle requires a kind;
  `legacy_unruled` is the only handle kind permitted a null reference, while `legacy_grandfathered`,
  `qualified`, and `soft_hold` require deferred composite
  `(handle_allocation_ref,id,handle_allocation_kind,handle)`→typed proof
  `(id,account_id,kind,handle)`. Runtime direct updates/inserts are revoked; the owner-controlled
  allocation function locks/revalidates the kind-specific decision, qualifying ledger/payment
  fact, or active unexpired hold selected by GATE-007 in the same transaction. Until that exact FK
  target/validator is ruled and migrated, the corresponding kind cannot activate.
- Account creation and its qualifying proof commit together. The transaction allocates both ULIDs,
  inserts both rows in either order, sets reciprocal `account.creation_proof_ref` and
  `account_creation_proof.account_id`, and passes the deferred proof→account FK plus the deferred
  account `(proof_ref,id,kind)`→proof `(id,account_id,kind)` composite FK and unique proof-per-account
  constraint only at commit; any missing, crossed-account, crossed-kind, or duplicate reciprocal
  reference rolls back the transaction. `legacy_unruled`→`legacy_grandfathered` commits only while
  attaching the matching durable approval proof in the same transaction.
- Verification first resolves a presented live different-account session and returns switch-required
  before account birth; that rollback path changes no account/proof/token/session/outbox/domain row.
  In cross-device mode, two distinct live tokens targeting one previously unknown canonical mailbox
  derive `SHA-256(ASCII("ever-now-account-email-lock-v1") || 0x00 || canonical_email_utf8)` and acquire its
  stable transaction advisory lock from the digest's first eight bytes interpreted as one signed
  big-endian two's-complement `i64` before the target token. Same-browser mode instead starts with the
  request-binding lock and reaches every affected mailbox only after token/outbox/attempt locks, exactly
  as defined by the mode-specific total order below. Both modes reuse an existing eligible account when
  present; only when no account row exists may they create at most the bounded continuation below.
  An existing ineligible/legacy_unruled row takes the separate fail-closed branch. Hash collision may only over-
  serialize. Under the
  ruled payment-only branch, an unknown mailbox creates no account/proof/session. The race may
  create at most one bounded paid-signup continuation and no unique-conflict path may partially consume
  a token or execute domain/ledger/provider work. Once payment creates the account, ordinary verification
  may mint sessions for it.
  - **Note (D105)**: "Under the ruled payment-only branch, an unknown mailbox creates no
    account/proof/session" is SPEC's reading, not the ruling's words, which say an account is created after
    payment (D105 binding constraint 1). Whether a sign-in link may create an account is **OPEN**
; see the D105 note beside `spec.md` FR-014.
- Existing rows migrate only to `legacy_unruled`; that label is not proof. GATE-001 may later attach
  an explicit decision/evidence reference or restrict launch eligibility, but no migration invents a
  payment/login proof from e-mail, session, or handle presence. `legacy_unruled` is neither eligible nor
  unknown: target readiness fails while any remains undispositioned, and a defense-in-depth verification
  encounter returns 503 with exact `Cache-Control: no-store` and no token/account/proof/session/continuation/provider/domain/
  ledger mutation. It never starts a charge or paid-signup continuation and cannot attempt duplicate birth.
- An account never changes id when it claims a handle.
- No free handle claim may bypass GATE-007's allocation/payment rule.
- Existing handles remain unchanged with `handle_allocation_kind=legacy_unruled` until GATE-007's
  inventory disposition; they are neither treated as paid nor silently revoked/transferred.

**Legacy e-mail audit**: before activation, run `ever-now-email-v1` over existing account, live-token,
and login-outbox addresses and group rejected forms plus canonical collisions. The audit emits only
non-PII counts/evidence ids. GATE-001/004 chooses compatibility/remediation; no automatic rewrite,
merge, or account-stranding transition is permitted, and public login responses stay neutral.

## Entity: `account_creation_proof`

This is a lifetime identity fact, not the expiring login-token row:

| Field | Type | Rule |
|---|---|---|
| `id` | text/ULID | Stable proof id referenced by exactly one account |
| `account_id` | text/ULID | Unique FK to `account(id)` `DEFERRABLE INITIALLY DEFERRED`; `(id,account_id,kind)` is also UNIQUE for the reciprocal composite FK |
| `kind` | enum | New target rows use `payment` or `legacy_grandfathered`; `verified_login` is retained only as a non-activatable historical compatibility value |
| `occurred_at` | timestamptz | DB transaction time |
| `verified_login_fingerprint` | bytea nullable | Exact 32-byte `ever-now-account-verified-login-proof-v1` digest retained only for parser/history compatibility; target account-birth functions reject this kind |
| `qualifying_payment_operation_id` | Feature 010 id nullable | Reciprocal FK to the exact `kind=capture` operation; arbitrary text is forbidden |
| `qualifying_provider_observation_id` | Feature 010 id nullable | Reciprocal FK to one authenticated immutable observation that advanced `provider_outcome_state=succeeded` |
| `consent_receipt_id` / `legal_package_id` | Feature 012 ids nullable | Exact consent receipt and published package accepted before provider dispatch |
| `action_fingerprint` | bytea(32) nullable | Exact immutable action-intent fingerprint shared by receipt and operation |
| `domain_subject` / `entity_ref` | typed refs nullable | Exact account-birth subject and purchased/claimed entity correlations |
| `amount_minor` / `currency` | integer + ISO code nullable | Exact capture money tuple; no float or conversion |
| `accountable_principal_id` / `funding_principal_id` | typed refs nullable | Exact Feature 011/012 principal mapping, never caller text |
| `legacy_decision_id` | text nullable | FK to an immutable typed approval row naming this account/kind; never a free-form reference |
| `schema_version` | integer | Meaning/version for durable audit |

An exact kind CHECK requires one and only one matching evidence column and nulls the others. Runtime
roles have no direct INSERT/UPDATE on proof/account reciprocal fields. An owner-owned SECURITY DEFINER
creation function with fixed search path and revoked PUBLIC execute is the sole boundary. Target creation
accepts only the exact Feature 012 qualifying lane: it locks one Feature 010 operation with `kind=capture`,
one immutable authenticated provider observation that advanced `provider_outcome_state=succeeded`, and
the reciprocal operation/subject/amount/currency/entity/accountable-principal/funding-principal/receipt/
  package/action-fingerprint correlations. In the same post-provider transaction it changes that operation's
  `application_state` from `pending` to `applied` and inserts account/proof/domain/ledger/outbox reciprocals
  plus one immutable account-created source event described below.
Setup, onboarding, authorization, action-required, pending, ambiguous, simulated, caller-asserted, crossed,
or already-incompatibly-applied evidence is structurally ineligible. For grandfathering the function locks
an immutable decision row matching account/kind. Missing/fake/expired/unsettled/cross-account/cross-mailbox/
cross-kind evidence fails before either row changes. A verified-login kind is rejected for new creation
even when a token is valid. The proof is retained for the account lifetime and is not governed by expired-
token cleanup. Deleting an expired token must leave account eligibility/proof verifiable without an FK to
the deleted row or unnecessary credential/PII retention.

**Note (D105)**: "`verified_login` is retained only as a non-activatable historical
compatibility value", "target account-birth functions reject this kind", "Target creation accepts only the
exact Feature 012 qualifying lane" and "A verified-login kind is rejected for new creation even when a token
is valid" rest on the reading D105 binding constraint 1 flags: that payment is the only way a new account
is born. Whether a sign-in link may create an account is **OPEN**, so none of
them is built until it is decided; see the D105 notes beside `spec.md` FR-014 and FR-023.

For `kind=verified_login`, `schema_version` MUST equal `1` and the fingerprint bytes are exactly
`SHA-256(ASCII("ever-now-account-verified-login-proof-v1") || 0x00 || account_id_ulid_raw16 ||
decode_lower_hex64(locked_login_token.token_hash))`. Account id MUST be one canonical 26-character ULID
decoding to 16 bytes; token hash MUST be canonical lowercase hex decoding to 32 bytes. The digest is a
32-byte `bytea` with an exact-length CHECK, computed inside the sole creation/consume transaction after
both source rows are locked. Other proof kinds require the column null; legacy rows never synthesize it.
The fixed v1 vector account bytes `000102030405060708090a0b0c0d0e0f` plus token-hash bytes
`202122232425262728292a2b2c2d2e2f303132333435363738393a3b3c3d3e3f` produces
`2533d43a8b69037236890876f2685d8a613dc5797d68430b61900fd9e9cba0ed`; swapped/truncated/noncanonical/
cross-account inputs MUST fail or differ.

## Entity: `account_created_source_event`

This is the immutable transactional handoff to Feature 011, not a second identity or authorization table.
Its strict wire/storage projection is `contracts/account-created-source-event.schema.json`.

| Field | Rule |
|---|---|
| `source_event_id` | Stable unique id allocated once before the account-birth transaction; retry never allocates another id |
| `event_type` / `schema_version` | Exact `identity.account_created_from_qualifying_capture.v1` / `1.0.0` |
| `account_id` / `account_creation_proof_id` | Exact reciprocal rows created in the same transaction |
| `identity_continuation_id` / `action_intent_id` | Immutable Feature 007 mapping settled by this capture |
| `payment_operation_id` / `provider_observation_id` | Exact Feature 010 `kind=capture` operation and authenticated success observation |
| `provider_outcome` / application transition | Exact `succeeded` and `pending` to `applied` transition |
| `consent_receipt_id` / `legal_package_version_id` | Exact Feature 012 evidence used before provider dispatch |
| `action_fingerprint_sha256` / `amount_minor` / `currency` | Same immutable action and money tuple as proof/operation/receipt |
| `occurred_at` | Database commit time |

The event is inserted in the same transaction as account, proof, operation application, domain, ledger and
outbox facts. A unique constraint on source-event id and on `(account_id, account_creation_proof_id)` prevents
duplicate source truth. Crash before commit leaves none of these facts; crash after commit replays the same
source-event id. Feature 011 consumes it with its own inbox/dedupe transaction and may append only one
non-authoritative `action_intent_account_evidence` relation. Duplicate delivery returns the existing inbox/
relation; reconciliation compares qualifying settled proofs to source-event/inbox ids and repairs only a
missing relation. It never creates an account, rewrites the original continuation namespace, or grants login,
account, post-purchase, agent, or operator authority. Raw/canonical e-mail is forbidden from the event.

## Entity: `handle_allocation_proof` *(shape conditional on GATE-007)*

| Field | Rule |
|---|---|
| `id`/`account_id`/`handle`/`kind` | Immutable proof id, matching account, exact canonical handle, and `legacy_grandfathered`/`qualified`/`soft_hold`; UNIQUE on `(id,account_id,kind,handle)` for the reciprocal FK |
| `qualifying_payment_fact_id` | Nullable real FK to GATE-007's selected settled payment/allocation fact; required only for the ruled qualified branch |
| `hold_id`/`expires_at`/`status` | Nullable real FK plus DB expiry/status required only for soft hold; allocation transaction locks and requires active/unexpired |
| `legacy_decision_id` | Nullable FK to immutable approval row matching account/handle/kind |
| `occurred_at`/`schema_version` | DB time and versioned meaning |

One exact kind CHECK selects one evidence branch. Runtime account/handle writers cannot insert/update
proofs or allocation columns directly. The restricted owner-owned allocation function locks the account,
canonical handle, and selected evidence; validates real source subject, kind, settled/active/expiry
state; inserts proof plus reciprocal account fields in one transaction; and relies on unique handle plus
proof FKs for races. Missing/fake/expired/cancelled/cross-account/cross-handle/cross-kind evidence and
direct SQL all fail. Existing handles remain `legacy_unruled` until GATE-007 supplies a typed disposition.

D88 adds a separate immutable handle-retirement generation. Public lookup/claim projects only reason-free
`410 handle_gone`; retirement reason, prior owner and release eligibility remain private. No Feature 007
session, claim function, owner role, compatibility path or direct SQL grant may release/reassign a retired or
reserved handle. Retired release is unavailable until Feature 011 publishes a distinct audited staff action
and capability contract; reserved release has no authorized branch. An approved reissue creates a new handle
identity generation with no FK/import edge to prior profile, history, feedback, rank, sales, ownership or
authorization records. A generation/namespace uniqueness constraint prevents the new identity from making
historic rows appear current. The machine-readable boundary is
`contracts/handle-retirement-policy.schema.json`; its invented-release fixture must remain invalid.

## Entity: `login_token` *(existing, additive indexes/metadata)*

| Field | Type | Rules |
|---|---|---|
| `token_hash` | text | Existing primary key: canonical lowercase 64-hex SHA-256 of OS-CSPRNG token; byte-oriented contracts decode exactly 32 bytes and reject non-canonical text |
| `email` | text | Exact normalized address used by admission |
| `created_at` | timestamptz | Database time, not application parameter |
| `expires_at` | timestamptz | Derived from same DB instant/configured TTL |
| `consumed_at` | timestamptz nullable | Set once by atomic consume using DB time |
| `superseded_at` | timestamptz nullable | DB time set by binding rotation or the winning consume; mutually exclusive with `consumed_at` |
| `supersession_reason` | enum nullable | `binding_rotated` or `binding_consumed`; present exactly when superseded |
| `superseded_by_admission_id`/`superseded_by_token_hash` | text nullable | Stable replacing request/winner correlation required by the corresponding reason; no raw bearer |
| `admission_id` | text/ULID | Correlates internal transaction without revealing scope keys/token |
| `mail_outbox_id` | bigint nullable | UNIQUE partial FK to the existing BIGINT identity outbox PK, `ON DELETE SET NULL`; nullable only after the credential row is terminal/redacted and cleanup has retained the required non-content correlation |
| `request_binding_hash` | text nullable | In GATE-002 same-browser mode, canonical lowercase 64-hex SHA-256 of `nonce32` extracted only after authenticating and canonical-parsing the full opaque request-binding grant, persisted at issuance; null in cross-device mode |
| `request_binding_expires_at` | timestamptz nullable | Exact authenticated DB expiry copied from the grant at issuance; non-null exactly with `request_binding_hash`, later than token creation, and the token expiry is no later; null in cross-device mode |

**Indexes**:

- Primary key on hash.
- Bounded cleanup index on `(expires_at, token_hash)` with an appropriate live/expired predicate if
  useful for the final cleanup query.
- Partial range index `(request_binding_hash, expires_at, token_hash) WHERE request_binding_hash IS NOT
  NULL AND consumed_at IS NULL AND superseded_at IS NULL` supports bounded live-binding supersession;
  the locked query also applies `expires_at > db_now` and never scans historical tokens.
- Do not add `(email, created_at)` as the admission mechanism; that remains historical work. It may
  exist only for support/audit with a demonstrated privacy and retention need.

**State machine**:

```text
issued -> consumed
   |       |  |
   |       |  +-> sibling superseded (reuse-live-binding)
   |       +----> expired/retained-until-cleanup
   +------------> superseded (newest-request-wins)
```

Consumed/superseded/expired/unknown share one public verification failure after the one successful
consume. A row can be consumed or superseded, never both; the locking transition checks explicit
terminal columns before derived DB-time expiry, and a loser makes no account/session/domain write.
In same-browser mode a prior no-JavaScript web round trip obtains an opaque request-binding grant from
the web-server-only non-mutating `POST /v1/auth/binding-grant`. The API samples PostgreSQL time, generates
32 OS-CSPRNG nonce bytes, and returns no DB/token/mail mutation. The grant is canonical base64url-no-pad
over `0x01 || u8(key_id_length) || key_id_utf8 || i64be(binding_expires_at_unix_microseconds) ||
nonce32 || origin_posture_byte || u16be(origin_length) || canonical_web_origin_ascii || mac32`, with
`mac32=HMAC-SHA256(key, ASCII("ever-now-login-request-binding-v1") || 0x00 || every preceding decoded grant
byte)`. One active plus immutable-id retained grant-MAC key set covers the maximum GATE-005 binding TTL.
This operation and `POST /v1/auth/inspect` exist only on a dedicated internal application listener absent
from the public proxy/router. Both require exactly one canonical
`x-ever-now-private-web-caller: v1.<key-id>.<base64url43-secret>` raw header before framework normalization
or body parsing, with key id matching `[A-Za-z0-9_-]{1,64}`; missing,
duplicate/folded, malformed, unknown, retired, or wrong values share one private/no-store 403 with no
lookup/mutation. The 32-byte OS-CSPRNG caller key is a separate read-only file projection mounted only into
the API/web-server workloads. Its one-active/one-previous ring rotates API-accept-new -> web-switch -> wait
the maximum in-flight bound plus zero-old-use evidence -> retire, with immutable non-reused ids/bytes.
External reachability returns 404 at the public router without forwarding.
The web stores the exact opaque grant in a host-only HttpOnly cookie and returns 303. Deployed HTTPS uses
`__Host-ever_now_login_request; Secure; Path=/`; exact official loopback HTTP uses
`ever_now_login_request; Path=/login`. A later request forwards the exact grant server-to-server.
The grant response exposes the authenticated expiry as `binding_expires_at_unix_us`; inspect exposes
`inspected_at_unix_us` and `token_expires_at_unix_us`. Each is canonical unsigned decimal ASCII in
0..253402300799999999, parsed directly to integer/BigInt with no sign, leading zero except the single value `0`, exponent, fraction,
offset/date grammar, JavaScript `Date`/`Number`, or rounding. Shared equality and +/-1-microsecond vectors
require the response decimal, decoded i64be grant value, DB timestamp, and intent-header i64be value to
denote identical microseconds.
Admission authenticates/canonical-parses it, requires its one post-lock DB time before the absolute expiry, derives
the lowercase-hex SHA-256 of `nonce32`, persists that hash atomically with token/mail, and sets token
expiry to `min(db_now + configured_link_ttl, binding_expires_at)`; a nonpositive/insufficient useful
interval refuses everything. The bounded binding TTL may outlive one link because the grant alone cannot
authenticate a login; no issuance response rotates or extends its grant/expiry. Inspect and consume
authenticate the forwarded current grant, derive the hash, and constant-time compare with this field
before revealing mailbox or mutating; missing/malformed/expired/wrong-origin/different-browser input is the neutral
link-invalid result. Cross-device mode requires all request binding inputs absent and this field null.
If same-browser mode is selected, GATE-002 also chooses `reuse-live-binding` or
`newest-request-wins`; both keep the already-echoed grant/nonce/hash/absolute expiry fixed for the binding epoch. Reuse leaves
all bound links live until first successful consume, which uses the live-binding index to supersede every
other still-live token plus pending credential mail sharing that binding across addresses before session
commit. Newest-wins uses that same current binding on admission and atomically supersedes every earlier
live bound token plus only not-yet-provider-started credential mail before inserting the new token/mail.
A provider-started attempt is reconciled under its existing state while its linked token remains neutral-
invalid. Network loss before API commit changes nothing; loss after commit leaves the browser holding the
binding required by the mailed token. Provider-delivered old links are neutral-invalid after supersession;
reverse delivery cannot mint a second session or write domain state. The request cookie is retained across
cancel/old-link/transient failure and clears on first successful consume or DB-confirmed terminal expiry.
No branch clears the current binding merely because an older link failed.
Same-browser admission and consumption acquire a binding-level transaction advisory lock before any
other shared verification/delivery lock. Its signed bigint is the first eight bytes, interpreted
signed big-endian two's complement, of
`SHA-256(ASCII("ever-now-request-binding-lock-v1") || 0x00 || request_binding_hash_raw32)`; collisions only
over-serialize. While holding it, enumerate and acquire every affected token/outbox/attempt/mailbox/
session/account/domain lock in the exact mode-specific total order below, recheck terminal/expiry/provider
state, and perform the one admission/consume plus sibling supersession atomically. Cross-device omits the
binding/sibling prefix and begins with its canonical-mailbox lock as specified below.
Two distinct same-binding tokens racing consume—same address or A/B—therefore elect exactly one session/
account/domain-effect winner and one neutral loser without each locking its own token first or deadlock.

## Value Object: `TrustedClientSource`

The socket peer is always parsed first. If it is not in GATE-006's exact trusted-proxy ranges, all
forwarded headers are ignored and the peer is the client source. If it is trusted, only the one
GATE-006-approved forwarded header grammar is accepted; conflicting/malformed header instances,
invalid address/port/zone syntax, or a chain from which no trustworthy source can be resolved fail
closed without consuming quota or issuing a token/mail. The chain is walked right-to-left from the
socket peer through trusted hops to the first non-trusted client hop.

Canonical key bytes are family-tagged. IPv4-mapped IPv6 normalizes to the same four IPv4 bytes.
IPv6 text forms normalize to one 16-byte address, then GATE-006's approved address-or-prefix length
is applied before keyed hashing (for example, an approved `/64` source budget rather than attacker-
rotatable `/128` addresses). Tests cover equivalent IPv4/IPv6 spellings and within/outside-prefix
rotation; raw addresses never appear in telemetry.

## Entity: `login_admission_scope`

One row serializes one bounded policy subject. The raw source/address is not required as a key.

| Field | Type | Rules |
|---|---|---|
| `id` | text/ULID | Primary key |
| `scope_kind` | enum/text | `provider`, `source`, or `address` |
| `scope_key_hash` | bytea | Keyed pseudonymous digest; provider/global uses a constant scoped value |
| `policy_version` | bigint | Non-authoritative last-observed policy version for audit/cleanup diagnostics; never a decision source |
| `digest_key_id` | text | Non-secret identifier of the keyed digest used for this row |
| `limit_value` | integer | Non-authoritative last-observed audit/cache value; decisions read the locked policy head |
| `window_nanos` | bigint | Non-authoritative last-observed audit/cache value; decisions read the locked policy head |
| `created_at` | timestamptz | DB time |
| `updated_at` | timestamptz | Last admission/cleanup, DB time |
| `expires_at` | timestamptz | When an idle scope is cleanup-eligible |

**Constraints**:

- `UNIQUE(scope_kind, digest_key_id, scope_key_hash)`; a policy-version change does not mint an
  unrelated subject/budget.
- The locked `login_admission_policy` head is the sole limit/window decision source. Scope metadata
  cannot override either active or predecessor policy values.
- `scope_key_hash` is exactly 32 raw bytes from
  `HMAC-SHA256(key, ASCII("ever-now-admission-scope-v1") || 0x00 || scope_kind_tag ||
  u16be(subject_length) || subject_bytes)`. Kind tags are provider `0x01`, source `0x02`, address `0x03`.
  Provider has zero subject bytes. Address uses exact `ever-now-email-v1` canonical ASCII. Source uses
  `family_tag || u8(prefix_bits) || network_bytes`: IPv4 `0x04 || 0x20 || raw4`; mapped IPv6 first
  becomes IPv4; IPv6 `0x06 || approved_prefix_0_to_128 || masked_network_order_raw16`, with host bits
  required zero. Unknown tags/lengths/unmasked bytes fail. A configured secret keeps leaked rows from
  becoming a list of source addresses/e-mails.
- Writer capability names serializer `ever-now-admission-scope-v1`; every Rust/SQL/overlapping-version
  implementation consumes one shared fixed keyed-vector file, including empty provider, address,
  IPv4/mapped-IPv4, IPv6-prefix, wrong-host-bit, framing, and old/new-key cases.
- Scope keys never appear in metrics/logs.

## Entity: `login_admission_event`

A bounded rolling-window set, not the permanent login history. Events are retained for a validated
maximum policy-transition horizon, not deleted merely because the current shorter window no longer
counts them; this permits a later window increase without forgetting recent attempts. A request
locks its scope row, counts every applicable old/new conservative policy window, prunes only beyond
the transition horizon, and inserts one event if admitted. Provider → source → address scope rows
are locked in a total order.

| Field | Type | Rules |
|---|---|---|
| `scope_id` | text/ULID | FK to `login_admission_scope`; cascade only under bounded retention |
| `admitted_at` | timestamptz | DB time from the admission transaction |
| `admission_id` | text/ULID | Correlates all scopes/token/mail for one request |

**Constraints/indexes**: `UNIQUE(scope_id, admission_id)` plus range index
`(scope_id, admitted_at, admission_id)`. One accepted request contributes at most one event to a
distinct scope even when old/new policies share its digest identity; the decision query is a range on one locked
scope. Rows per scope are bounded by the validated limit/window and maximum transition horizon, not
permanent token history; out-of-horizon rows and idle scopes are removed in bounded cleanup batches.

## Entity: `login_admission_policy`

One singleton/versioned database head is authoritative for all replicas. Environment configuration
may propose initial values, but a writer whose compiled capability/config cannot honor the active
head is not ready and cannot serve login admission.

| Field | Type | Rules |
|---|---|---|
| `active_version` | bigint | Monotonic database-owned policy version |
| `mode` | enum | `legacy`, then DB-owned no-issuance `draining`, then `active`; exact-cap claims apply only in `active` mode |
| `activation_epoch`/`activated_at` | bigint/timestamptz | Recorded DB cutover generation/time |
| `address/source/provider_limit/window` | bounded values | Active GATE-006 values used by every writer |
| `previous_address/source/provider_limit/window` | bounded values nullable | Complete conservative predecessor policy during the sole active transition |
| `active_digest_key_id` | text | Non-secret key identifier; key material remains outside the DB |
| `active_digest_key_generation`/`active_digest_key_fingerprint` | positive bigint/32 bytes | Monotonic installation-scoped generation plus domain-separated SHA-256 fingerprint; binds projected material without storing it |
| `previous_digest_key_id` | text nullable | Rotation overlap key |
| `previous_digest_key_generation`/`previous_digest_key_fingerprint` | positive bigint/32 bytes nullable | Complete predecessor binding during the sole transition |
| `highest_digest_key_generation` | positive bigint | High-water mark; an id/generation is never reused after retirement |
| `transition_state` | enum | `idle` or `active`; a second transition is rejected while active |
| `transition_started_at`/`transition_until` | timestamptz nullable | DB instants spanning at least the longest old/new admission window |
| `drain_until` | timestamptz nullable | In `draining`, at least the longest legacy/new window; every issuer is refused |
| `retained_history_horizon` | interval | Validated upper bound at least as long as any allowed transition window |
| `required_writer_capability` | text | Readiness rejects older policy/digest semantics |
| `updated_at` | timestamptz | Database cutover instant/audit evidence |

Policy changes happen only after every public writer reports the required capability. During the one
active policy/digest transition, a request computes, locks, inspects, and records every applicable old
and new pseudonymous scope key under the complete old and new limits/windows; admission succeeds only
if both policies pass. The predecessor is retired only after `transition_until` and after its history
is outside the maximum horizon. An `A -> B -> C` policy or `K1 -> K2 -> K3` digest change while the
first transition is active is rejected, rather than overwriting the only conservative bridge. A
mixed-version/two-pool test must prove the transition cannot exceed either budget. A window larger
than retained history is rejected; policy change never resurrects a forgotten interval or silently
starts from zero.

The API/auth issuer receives a bounded admission-digest projection that contains exactly one immutable
id/generation/key while idle and exactly active plus previous while `transition_state=active`. It derives
`SHA-256(ASCII("ever-now-admission-key-fingerprint-v1") || 0x00 || raw_key32)` and constant-time matches the head
fingerprint before readiness. Missing, extra, repeated-generation, id reuse, same-id/different-key,
wrong-fingerprint, or attempted K3 material fails closed. The previous projection may be removed only
after `transition_until` and the retained-history horizon have both elapsed in DB time; web, mail,
migrator, support, and ordinary DB roles never receive these secret keys.

The additive migration installs a database insert-shape guard on login-token creation. While the head
is `legacy`, old binaries may finish through the legacy path and capable binaries do not claim
new-budget exactness. Activation first proves every writer capable, locks the head, and enters
`draining`; both legacy and new issuance then receive neutral `identity_unavailable`, while the guard
rejects a paused old transaction. After DB time passes `drain_until`, which is at least the longest
legacy/new admission window, the head atomically enters `active` and records the epoch. This deliberate
maintenance drain avoids pretending unrecorded legacy source traffic is an empty budget. Only
capability-aware replicas may overlap during later policy/digest transitions.

**Admission algorithm**:

```text
BEGIN
parse GATE-002 mode and request-binding inputs before mutation
if same-browser: authenticate the canonical grant, acquire its binding advisory lock first, and retain its absolute expiry
if cross-device: require every request-binding field absent
lock/read the authoritative policy head; fail if writer capability/key set cannot honor it
if mode != active: ROLLBACK; return neutral identity_unavailable
derive every (scope_kind,digest_key_id,scope_key_hash) required by old/new policy+key states
deduplicate identical scope identities, then lock/upsert each once in stable kind/key/hash order
db_now := exactly one clock_timestamp() sample after all policy/scope lock waits
for every old/new policy and provider/source/address mapping:
  read that policy's limit/window only from the locked head
  inspect events active exactly when admitted_at + that policy window > db_now (equality is expired)
  collect each exhausted policy/scope's oldest_active + that policy window
if any scope is exhausted:
  retry_at := max collected instant
  retry_after_seconds := max(1, ceil((retry_at - db_now) / 1 second))
  ROLLBACK; return neutral refusal with identical body seconds and HTTP Retry-After
insert one admission event per distinct scope identity at db_now; UNIQUE(scope_id,admission_id) guards replay
if same-browser:
  require db_now < binding_expires_at and canonical grant authentication still matches
  token_expires_at := min(db_now + configured_link_ttl, binding_expires_at)
  require token_expires_at - db_now >= configured request_binding_min_useful_seconds
else:
  token_expires_at := db_now + configured_link_ttl
insert login_token(hash, ..., db_now, token_expires_at)
insert credential-classified mail outbox row
COMMIT
```

Admission never synchronously purges historical events. T093 owns indexed `FOR UPDATE SKIP LOCKED`
bounded batches; an optional hot-path cleanup may delete at most one signed-policy batch and MUST NOT be
required for the admission decision. A single scope with one million out-of-horizon rows therefore still
has bounded request work and uses the indexed live-window range rather than backlog-sized deletion.

If product policy chooses a different exact rolling algorithm, it must preserve bounded work,
cross-replica atomicity, exact configured-limit semantics, and one post-lock PostgreSQL clock scalar reused
for every decision/write/retry instant. `transaction_timestamp()` or a pre-lock statement timestamp is
forbidden because lock waiting can make it older than an already-recorded competing event.
Every token/session/grant/intent is live only when the reused DB scalar is strictly less than its
`expires_at` and no terminal/revocation marker exists; equality is dead. Cleanup uses
`expires_at <= db_now` plus separate reference/retention predicates. Shared equality and
±1-microsecond fixtures cover old/new policy, token, session, grant, intent, provider guard, and cleanup.

## Cross-spec entity: `identity_continuation` *(owned by Feature 007)*

The shared downstream boundary has an opaque continuation ULID, exact canonical e-mail (PII under the
private continuation role), `kind=payment_signup`, DB `created_at`/`expires_at`, nullable DB
`terminal_at`, and state `active|settled|cancelled|expired`. A partial UNIQUE index on
`(canonical_email, kind)` for `active` rows permits only one active payment-signup continuation per mailbox.
`identity_continuation_token` maps each token hash to exactly one continuation. Each link stores a nullable
non-cascading `source_token_hash` FK plus immutable `linked_token_expires_at`,
`continuation_expires_at_at_link`, signed-policy id/generation/digest,
`resume_capability_ttl_seconds_at_link`, and nullable immutable
`request_binding_hash`/`request_binding_expires_at`, `action_intent_id_at_link`,
`action_intent_expires_at_at_link`, and `resume_authority_expires_at`, copied/derived from the locked source
rows and active signed policy at link time. The database requires the copied token expiry and binding fields
to equal the source row while its FK is attached, the continuation snapshot to equal the locked continuation
expiry after the current token's same-transaction greatest-expiry update, the action-intent snapshot to equal the exact mapped immutable
row, and the policy fields to reference the journaled immutable policy generation. A non-null action-intent
reference has a composite deferred FK to the exact
`(continuation_id, action_intent_id)` mapping; a null reference requires null authority expiry. A non-null
reference requires
`resume_authority_expires_at = least(linked_at + resume_capability_ttl_seconds_at_link,
linked_token_expires_at, continuation_expires_at_at_link, action_intent_expires_at_at_link,
request_binding_expires_at)` for same-browser mode and the same formula without the final term for cross-
device mode. The link-local snapshots make the exact least-of equality enforceable without a cross-table or
mutable-configuration SQL CHECK; the owner-owned linking function locks and validates every source before
insert. Checked arithmetic overflow refuses the link. Equality is dead, and no later token/continuation or
policy extension may change the snapshot. Cross-device links copy null binding fields.
Login-token cleanup may detach only `source_token_hash`, after the equality check, and MUST retain the
expiry/binding/action-intent/authority snapshot until continuation cleanup, so purging a shorter-lived token cannot make the
complete same-browser lock set unreconstructible.
`identity_continuation_action_intent` is also Feature-007-owned and maps each immutable action-intent id
once when signed-out acquisition supplies one through Feature 007's typed transactional creation port.
Features 009/010/012 have no direct writer. The downstream action intent MUST expose immutable DB `created_at`/`expires_at`,
with `expires_at = least(created_at + identity_continuation_action_intent_ttl_seconds, linked continuation
expires_at at creation)` and equality dead; later token linkage never extends it. Its owner exposes the exact
terminal/execution classes `unexecuted`, `provider_started_or_ambiguous`, `provider_terminal_unapplied`,
`applied`, `cancelled`, and `expired` without shadowing Feature 010's richer operation states. Under the
canonical-mailbox advisory lock, Feature 007's typed transactional creation port selects/inserts the active
row and atomically links exactly one frozen acquisition action intent plus its current live token. The port
requires that non-null intent; a pure `/v1/auth/login` request never creates an `identity_continuation`,
never creates a zero-intent mapping, and cannot later be upgraded into an acquisition by body input.
Explicit verification of a pure-login token for a truly unknown mailbox terminally consumes only that token
and returns private/no-store `account_required` with no continuation/authority/action/provider/domain/ledger
effect. Starting a purchase is a new signed-out acquisition with its own frozen action and bounded mailbox
carrier. For an acquisition continuation, initial `expires_at` byte-equals the linked token's DB expiry.
Linking a later-expiring live acquisition token under the same frozen action sets
`expires_at=greatest(current expires_at, token expires_at)`; it never shortens the continuation. An active row
may become `expired` only when locked DB time is at/after `expires_at`, at which
point no linked token can still be live and no linked action intent is provider-started, ambiguous, or
provider-terminal-unapplied. Active-to-cancelled atomically revokes every still-unconsumed linked token and
terminally cancels every unexecuted linked intent under the same mailbox/intent locks. If a linked intent has
already reached provider-started/ambiguous, cancel/expiry records a no-new-execution request but MUST keep the
continuation nonterminal until Feature 010 reconciliation reaches a verified terminal result and the ruled
application/compensation path completes; it never guesses cancellation after external I/O. Active-to-settled preserves still-live tokens so the newly created account
can use ordinary explicit verification; because the account now exists, retry follows account verification
rather than creating/reusing a continuation. Terminal states never return to active. Two distinct live
acquisition tokens for the same mailbox and frozen action therefore reuse one continuation id/cardinality
and both receive the same status-only 202; retries insert no extra
notification mail/outbox beyond the already-permitted continuation, payment-provider checkout/charge,
domain, or ledger effect. Downstream settlement consumes the continuation under the same mailbox lock only
after the exact Feature 010 `kind=capture` authenticated-success observation and Feature 012 reciprocal
correlations advance `application_state pending->applied`; that transaction creates the account/proof but
no browser session, and each linked
owned intent is executed idempotently by Features 009/010 only after Feature 012 legal-version consent.
The still-live token must then pass ordinary explicit verification; its single consume winner mints the
session. Expiry/cancel leaves no account. The signed GATE-005
`identity_continuation_terminal_pii_retention_seconds` bounds terminal canonical-email PII: cleanup is due
at the later of `terminal_at +` that value and the greatest linked token expiry, then atomically redacts the
canonical e-mail and detaches token hashes while retaining only non-content continuation/idempotency facts.
No cleanup may delete a live-token mapping or allow a second active row early. Until those features adopt this exact table/action
contract and tests, Feature 007 target acceptance is blocked. Feature 007 owns every continuation table,
transition function and writer grant; Features 009/010/012 use only its typed port and reciprocal drift
fixtures, so no package may add a parallel continuation row or direct writer.

**Note (D105)**: "Explicit verification of a pure-login token for a truly unknown mailbox
terminally consumes only that token and returns private/no-store `account_required`" in the paragraph above
is the reading D105 binding constraint 1 flags, and so is the acquisition half: settlement "creates the
account/proof", "Active-to-settled preserves still-live tokens so the newly created account can use ordinary
explicit verification" and "Expiry/cancel leaves no account". Whether a sign-in link may create an account
is **OPEN**, so neither branch is built until it is decided; see the D105 note beside
`spec.md` FR-014, which holds all of FR-014 until then.

The mailbox-owned resume/status authority reuses the already-live raw login token rather than creating a
second bearer. After a 202 whose token link has non-null `action_intent_id_at_link`, the web server replaces
the verification intent with a purpose-separated AES-GCM continuation envelope holding that token until the
immutable `resume_authority_expires_at`. Deployed HTTPS uses
`__Host-ever_now_continue; Secure; HttpOnly; SameSite=Lax; Path=/`; official loopback HTTP uses
`ever_now_continue; HttpOnly; SameSite=Lax; Path=/login/continue`. The envelope shares the retained web-intent
key ring and canonical framing but uses AAD domain `ever-now-web-continuation-v1`, literal path
`/login/continue`, the immutable authority expiry, exact origin posture/origin, and token plaintext framing;
verification-intent and continuation envelopes cannot substitute for one another. Pure login has no
continuation link and issues none.

The consuming verification action returns the exact immutable authority expiry to its server-side web caller
only in the conditional `X-Ever-Now-Continuation-Expires-At-Unix-Us` response header. Presence means the locked
token link has the non-null exact intent mapping; absence accompanies the terminal pure-login
`account_required` result and means no continuation exists. The value is
canonical unsigned base-10 Unix microseconds with no whitespace. The web server already holds the raw token
from the opened verification intent, seals the continuation envelope against that DB expiry, derives a
conservative cookie `Max-Age`, strips this internal handoff header from the browser response, and emits the
unchanged exact `{ "status": "continue_payment" }` JSON. The pure-login branch instead emits
`{ "status": "account_required" }`, sets no continuation cookie/header and exposes only a public
marketplace link without a preauthorized action. It MUST NOT infer intent presence or compute the
security expiry from application time, a caller boolean, or a browser-supplied id.

`GET /login/continue` is scanner-safe status; exact empty-form same-origin `POST /login/continue` is resume.
Only server middleware at those routes opens the cookie and calls the private-listener
`POST /v1/auth/continuation/status` or `/v1/auth/continuation/resume`. The JSON contains only the raw token
and same-browser request-binding grant; it accepts no e-mail/account/continuation/intent/provider id. The
private caller proves the web workload, never mailbox ownership. The API hashes the token, pre-reads its
link, then uses the mode order below and revalidates exact link/action/expiry/binding after all waits. Status
is read-only/replayable. Resume cannot call current Feature 010 T075 because that surface is session/actor-
scoped. Target acceptance is blocked on `F010-IDENTITY-CONTINUATION-PORT-v1` with the exact two operations,
three-field authority-resolution input, Feature-010-derived downstream tuple/key, and four coarse statuses
defined below. It has no HTTP route, caller-supplied operation id, mailbox token, binding grant, legal payload
or actor override. Until Feature 010 publishes/adopts that exact port and
reciprocal drift fixtures, resume remains unavailable; Feature 007 cannot create a second provider operation
or local payment state machine. Neither call mints an account/session.

`F010-IDENTITY-CONTINUATION-PORT-v1` is a blocking reciprocal contract, not an already implemented seam.
Feature 010 must own its private in-process implementation with exactly two operations:
`getIdentityBoundActionStatus` and `resumeIdentityBoundAction`. Only
`Feature007-private-capability-v1` may call it after Feature 007 opens `ever-now-continuation-authority-v1`.
The request contains exactly `feature007_authority_resolution_id`, `authority_binding_sha256`, and
`authority_expires_at`. Feature 010 then locks/re-reads the immutable identity-continuation/action-intent
link and current payment truth, rejects expiry/binding/caller drift, and derives
`identity_continuation_id`, `action_intent_id`, `action_id`, `contract_version`, and
`internally_derived_key` itself. The browser/caller supplies none of those fields and no account,
payment-operation, provider, legal-challenge, raw-token/grant, or idempotency selector.

Status/resume return only `unavailable|pending|completed|action_required` to Feature 007; Feature 010 may call
fixed Feature 011/012 internal ports only after the same revalidation. The port has no HTTP route and creates
no account/session or post-purchase authority. Current Feature 010 T075 is the required incompatible negative.
The strict descriptor and mismatch fixtures are
`contracts/identity-continuation-port.schema.json` and `contracts/examples/identity-continuation-port.*.json`.
Feature 007 launch/resume acceptance remains `feature_dependency_unavailable` until Feature 010 publishes
that exact identifier/signature and both packages verify identical descriptor bytes.

The sole browser-visible projection is `continue_payment` for live `unexecuted`, `processing` for
`provider_started_or_ambiguous|provider_terminal_unapplied`, `completed` for `applied`, or `unavailable`
for missing/malformed/unknown/expired/revoked/unlinked/cancelled/expired/hidden state. No raw intent/provider
id or payload is returned. Every unavailable case has the same private/no-store web status/body/timing class,
clears the continuation cookie, and performs no provider/domain/ledger mutation; an agent, operator,
private-caller credential, e-mail, or account id cannot substitute for the token+binding authority.

Continuation terminal transitions use the same mode-specific total order as verification. Cross-device
settle/cancel/expiry/cleanup acquires the canonical-mailbox advisory lock, then every linked token, outbox,
and attempt in canonical per-set order before re-reading state/time and transitioning. Same-browser first
snapshots every distinct non-null request-binding hash referenced by linked tokens, acquires all corresponding
binding advisory locks in ascending raw-hash order, then locks the complete linked token/outbox/attempt sets,
then the canonical mailbox, then every linked action-intent row in ascending immutable id order. Cross-device
starts at the mailbox, then locks the same linked token/outbox/attempt and action-intent sets. The binding set
comes from the immutable link snapshots, including links whose source login-token FK has already been detached.
Under the mailbox lock it re-reads the exact link/binding/intent set and continuation state; any snapshot drift
rolls back and retries from the new complete set. No transition path may acquire a binding after the mailbox.
A concurrent verifier/linker follows binding->token->outbox->attempt->mailbox->action-intent, rechecks active
state after its final wait, and can never attach to a terminal continuation. A downstream intent executor MUST
start at the canonical-mailbox lock, then lock its action intent, sample DB time after the final wait, and
require continuation active, intent unexecuted, and `db_now < action_intent.expires_at` before the first provider
call; cancellation/expiry and execution therefore share mailbox->intent order. Only after this final recheck
may cancel revoke linked tokens and cancel only unexecuted intents, settle preserve tokens and mark the verified
provider result application, expiry expire unexecuted intents and mark terminal only when no external result is unresolved,
or cleanup detach expired links/redact PII. Multi-browser same-mailbox reversed-start races therefore have
one complete ordered result rather than deadlock, partial cancellation, lost settlement, or early cleanup.
Continuation authority pre-reads only to discover the lock set. Same-browser status/resume then locks the
snapshotted binding, source token, canonical mailbox, mapped action intent, and token-link row; cross-device
locks mailbox, source token, mapped action intent, and link row. It re-reads the exact mapping and DB time
after the last wait and rolls back/retries on drift. Cancel/expiry/cleanup locks each affected authority-
bearing token-link after its mapped intent in canonical token-hash order. Thus neither authority lookup nor
cookie replay introduces a mailbox->binding or intent->mailbox inversion.

## Entity: `session` *(existing, additive cleanup index)*

| Field | Type | Rules |
|---|---|---|
| `token_hash` | text | Existing primary key: canonical lowercase 64-hex SHA-256; raw token never stored |
| `account_id` | text/ULID | FK to account |
| `created_at` | timestamptz | DB time |
| `expires_at` | timestamptz | Same DB instant + configured TTL |
| `revoked_at` | timestamptz nullable | Set idempotently using DB time |

**Indexes**: existing account lookup plus `(expires_at, token_hash)`/revocation cleanup support.

**State machine**:

```text
live -> revoked -> cleanup-eligible
  |
  +-> expired -> cleanup-eligible
```

Unknown/revoked/expired resolve to the same unauthenticated result.

**Protected-mutation linearization**: the action transaction resolves the candidate session, then acquires
the complete shared suffix—session row, account row, and affected domain rows—in canonical order. Only
after the final lock wait does it sample one `clock_timestamp()` scalar, recheck session/account/domain
state, and perform the ownership/money write before releasing that transaction. Logout/revocation uses
the applicable prefix of the same suffix and samples time only after its final lock. A barrier
race therefore has exactly two lawful outcomes: the mutation commits before revocation/expiry, or
revocation/expiry wins and the mutation writes nothing.

Verification uses one mode-specific total order. For an unknown canonical mailbox this order may record
only one bounded mailbox-controlled paid-signup continuation under the downstream shared boundary below;
it leaves the token live/unconsumed, returns 202 with exact `Cache-Control: no-store` `{ "status": "continue_payment" }`, and
cannot create an account/session or execute new notification-provider, payment-provider checkout/charge,
domain, or ledger work. A retry before DB token expiry
reuses the same continuation/202; at expiry it becomes the ordinary neutral 401. Same-browser acquires the binding advisory lock first,
then every affected live sibling `login_token` in ascending raw token-hash bytes, corresponding
`mail_outbox` rows by ascending positive BIGINT id, corresponding `mail_delivery_attempt` rows by
ascending canonical attempt id, all affected canonical-mailbox advisory locks by ascending canonical
UTF-8 bytes, linked action-intent rows by ascending immutable id, continuation token-link rows by ascending
raw token hash, old/new session rows by ascending raw session-hash bytes, existing/new account rows by
ascending canonical ULID raw16, then domain rows by their canonical primary key. Cross-device has no
binding/sibling set and acquires the canonical-mailbox advisory lock first, then target token, target
outbox/attempt if present, linked action-intent, continuation token-link, session, account, and domain rows in those same ascending encodings. Protected
actions use the shared session->account->domain suffix; delivery/cleanup use
binding(if any)->token->outbox->attempt and never invert it. GATE-002 selects one mode; mixed-mode
writers fail readiness. Revocation takes only the applicable suffix in the same order and may never invert
it. After the final lock, sample one `clock_timestamp()` and reuse it for expiry, consume, revoke, proof,
and new-session timestamps. An earlier-started transaction that waited across an expiry boundary cannot
use its fixed transaction/statement start time to authorize. Same-address/A-to-B/reverse-order,
verification-versus-revocation/profile/money, and verifier-versus-sender/cleaner barriers in both modes
prove zero deadlock/partial mutation/duplicate send.

**Note (D105)**: "For an unknown canonical mailbox this order ... cannot create an
account/session" at the start of the paragraph above is the reading D105 binding constraint 1 flags.
Whether a sign-in link may create an account is **OPEN**, so that
clause is not built until it is decided; see the D105 note beside `spec.md` FR-014.

## Entity: `credential_payload_policy`

A singleton DB-owned cutover head prevents mixed writers from reintroducing plaintext credentials:

| Field | Type | Rule |
|---|---|---|
| `mode` | enum | `observe` during additive rollout, then `hpke_required` |
| `epoch`/`activated_at` | bigint/timestamptz | Monotonic DB cutover evidence |
| `required_writer_capability` | text | Exact `hpke-rfc9180-v1` suite/AAD format every login writer must report |
| `active_seal_key_id` | text | One non-secret id for the current HPKE public seal key |
| `retained_decrypt_key_ids` | text set/reference | Immutable ids for every still-referenced decrypt-only private key; not a two-slot ring |
| `active_recipient_digest_key_id` | text | One non-secret id for the issuer's current recipient-HMAC key |
| `retained_recipient_digest_key_ids` | text set/reference | Immutable ids required to revalidate every referenced row before delivery; no id reuse |
| `maximum_retained_key_count` | positive bounded integer | Rotation is rejected when full; a referenced key is never evicted to make room |

The DB enforcement path classifies login-template inserts. Once `hpke_required`, it rejects any new
login mail missing credential ULID, fixed suite/version, 32-byte HPKE `enc`, ciphertext/tag, canonical
hash/digest/template/expiry AAD components, or the exact redacted body placeholder. A paused/old
writer therefore fails closed after the epoch rather than adding plaintext. New delivery workers
refuse all legacy plaintext rows regardless of policy mode.

### Runtime database roles and key ownership

The one Postgres service uses five distinct principals. Four are password-bearing LOGIN roles and
one is a credential-free NOLOGIN object owner. Every secret value remains outside this package:

| Process/principal | Exact connection projection | Allowed boundary | Forbidden boundary |
|---|---|---|---|
| Init/bootstrap LOGIN (`ever_now_bootstrap`) | Postgres and the one-shot bootstrap read `/run/secrets/ever-now-db/bootstrap.password` through the non-secret `POSTGRES_PASSWORD_FILE` path; host=`postgres`, port=`5432`, database/user=`ever_now`/`ever_now_bootstrap` are discrete non-secret settings | Initialize the database and parameter-bind creation/grants for the other principals | Any long-running runtime projection; application/mail operation after bootstrap |
| Migration LOGIN (`ever_now_migrator NOINHERIT`) | Discrete `EVER_NOW_DB_HOST`, `EVER_NOW_DB_PORT`, `EVER_NOW_DB_NAME`, `EVER_NOW_DB_USER=ever_now_migrator`, and `EVER_NOW_DB_PASSWORD_FILE=/run/secrets/ever-now-db/migrator.password` | One-shot migration process may `SET ROLE ever_now_auth_owner`; audited legacy seal/suppress migration receives public seal plus recipient-digest keys | Direct inherited object privileges; long-running API/worker use; secret values in output |
| Object owner (`ever_now_auth_owner NOLOGIN`) | No connection and no password/file | Owns `ever_now_auth_private`, `ever_now_auth_api`, their objects/functions, and exact touched public tables `account`, `login_token`, `session`, `mail_outbox` plus their sequences/indexes/constraints; reached only by explicit migrator `SET ROLE` | LOGIN, unrelated money/domain ownership, runtime membership, application/mail execution, or secret projection |
| API/auth issuer (`ever_now_auth_issuer`) | The same discrete `EVER_NOW_DB_HOST/PORT/NAME/USER` settings plus `EVER_NOW_DB_PASSWORD_FILE=/run/secrets/ever-now-db/issuer.password`; the driver reads password bytes from that file in-process | Normal app actions plus EXECUTE on a versioned SECURITY DEFINER credential-mail insert function; receives active HPKE public seal, active recipient-digest, and exactly the policy-head active/previous admission-digest key set | SELECT on `credential_enc`/ciphertext, delivery lease/state functions, private HPKE keys, retained recipient-digest keys, admission keys outside the exact active/previous set, migrator/owner membership |
| Mail-only mode of the existing Rust worker (`ever_now_mail_delivery`) | The same discrete settings with `EVER_NOW_DB_USER=ever_now_mail_delivery` and `EVER_NOW_DB_PASSWORD_FILE=/run/secrets/ever-now-db/delivery.password`; the driver reads password bytes from that file in-process | SELECT through a restricted delivery view and EXECUTE claim/attempt/result/redaction functions; receives the active plus retained decrypt-only private-key set and referenced recipient-digest key set | Account/session/admission/money writes, schema migration, plaintext legacy rows outside the migration function, migrator/owner membership |

The complete role-attribute contract is normative, not shorthand. `ever_now_bootstrap` is the durable but
non-runtime recovery authority: `LOGIN SUPERUSER CREATEDB CREATEROLE NOINHERIT NOREPLICATION
NOBYPASSRLS`. Its random password file is projected only into Postgres initialization and an explicitly
invoked one-shot maintenance runner—never API/web/worker/migrator containers—and the role owns no
application object. Every use requires the global migration lock plus either exact fresh provenance or
the signed migration-evidence gate, writes a non-secret audit record, and drops the projection on exit;
there is no ordinary application path to it. This deliberate authority enables restart-time upgrades,
role-attribute repair, prior-owner rollback, and legacy-role recovery before redaction without a default
credential. `ever_now_migrator`, `ever_now_auth_issuer`, and
`ever_now_mail_delivery` are each `LOGIN NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION
NOBYPASSRLS`. `ever_now_auth_owner` and every preserved legacy/admin role after cutover are `NOLOGIN
NOSUPERUSER NOCREATEDB NOCREATEROLE NOINHERIT NOREPLICATION NOBYPASSRLS`. `rolcanlogin`, `rolsuper`,
`rolcreatedb`, `rolcreaterole`, `rolinherit`, `rolreplication`, and `rolbypassrls` are all asserted by the
redacted probe for every named role. A pre-existing/adopted non-bootstrap role with any excess/mismatch
fails readiness; only the evidence-gated maintenance runner using `ever_now_bootstrap` may explicitly repair
it, and never silently during ordinary boot.

`EVER_NOW_DB_PASSWORD_FILE` and `POSTGRES_PASSWORD_FILE` contain non-secret paths only. No process composes
or exports a credential-bearing URI: it combines the discrete host/port/database/user values with
password bytes read directly from its single read-only file when configuring the Postgres driver.

The API insert function accepts already-sealed, exactly versioned fields, validates policy/body/
lengths, writes the generic BIGINT outbox row, and returns only its id. Direct issuer INSERT/SELECT
of sensitive columns is revoked. The delivery view/functions expose only fields necessary to open and
record a lease/attempt; ordinary/support views remain redacted. The mail-delivery mode is an existing
binary mode, not a new stateful service.

Every `SECURITY DEFINER` function lives in `ever_now_auth_api`, has exact
`SET search_path = pg_catalog, ever_now_auth_private, pg_temp` (`pg_temp` last), schema-qualifies every
table/function reference anyway, is owned by `ever_now_auth_owner NOLOGIN`, revokes EXECUTE
from `PUBLIC`, and grants EXECUTE only to the exact runtime role that needs it. Issuer and delivery
roles have only necessary USAGE/EXECUTE and no schema, table, or function creation rights. Upgrade and
boot integration tests inspect catalogs and exercise the actual roles, including a hostile same-name
temporary object, so default PUBLIC privileges, temp/search-path shadowing, or an over-privileged
runtime credential cannot bypass the boundary.

Each process performs a non-mutating privilege/capability probe at boot/readiness and fails closed if
it has a migration/admin credential, the wrong function/view version, excess sensitive-column access,
missing required access, or the wrong public/private key capability. The API refuses any private-key
configuration; non-mail workers refuse it too. Integration tests boot the real processes with all
four LOGIN roles plus the NOLOGIN owner and prove the exact allow/deny matrix without printing
connection strings or keys. Catalog tests prove the migrator is `NOINHERIT`, can only reach object
ownership via explicit `SET ROLE`, and cannot grant or leave owner/migrator membership or inherited
privileges on either runtime role. Fresh creation and backup-gated upgrade transfer and assert the exact
touched-public-object owner set above while retaining narrow runtime grants; before irreversible
redaction, generated bootstrap authority can transactionally restore recorded prior owners as rollback.

## Entity: Credential-Classified Mail Outbox Record

The existing `mail_outbox` is generic, but a magic-link payload contains a raw bearer credential.
The corrected design MUST classify and constrain that row.

| Field/concept | Rule |
|---|---|
| `id` | Existing BIGINT identity primary key; remains unchanged/additive-compatible |
| `credential_id` | New nullable TEXT ULID, unique for credential rows; canonical decode yields the 16 AAD bytes |
| `to_email` | Existing normalized e-mail; protected PII, never metric/log label |
| `body` | Existing NOT NULL text; exact `[credential:hpke-rfc9180-v1]` after seal/redaction, never null and never raw link |
| `credential_format` | `plaintext_legacy` only for inventoried pre-cutover rows, or exact `hpke-rfc9180-v1`; unknown values fail closed |
| `credential_suite` | Fixed RFC 9180 ids `kem=0x0020`, `kdf=0x0001`, `aead=0x0003`; any other suite fails closed |
| `credential_ciphertext` | HPKE ChaCha20Poly1305 ciphertext+tag containing exact v1 origin+token plaintext; never selected by ordinary outbox views |
| `credential_key_id`/`credential_enc` | Immutable delivery X25519 key id plus exact 32-byte encapsulated key; id resolves through active/retained set |
| `credential_token_hash` | Persisted existing-format canonical lowercase 64-hex text; exact decode supplies 32 AAD bytes even after token cleanup |
| `recipient_digest_version`/`recipient_digest`/`recipient_digest_key_id` | Version `1`, exact 32-byte persisted HMAC-SHA256 digest, and non-secret key id; delivery first recomputes it from canonical `to_email` with the referenced secret, then reconstructs AAD from the verified persisted bytes |
| `credential_template_kind` | Persisted smallint; `1` is the only v1 magic-link mapping with exact subject ASCII `Your Ever Now sign-in link`, unknown values fail closed |
| `credential_aad_version` | Persisted smallint `1`; unknown values fail closed |
| credential info/AAD | Info is ASCII `ever-now-mail-credential-v1`; AAD is `0x01 || credential_ulid_raw16 || decode_lower_hex64(token_hash) || 0x01 || recipient_digest32 || 0x01 || origin_posture_byte || u16be(origin_length) || canonical_web_origin_ascii || expires_at_unix_micros_i64be` |
| credential plaintext/link | `0x01 || u16be(origin_length) || canonical_web_origin_ascii || raw_token_lower_hex64`; after validation, link bytes are exactly `origin || /login/verify?token= || token` |
| `token_expires_at` | Sender MUST NOT deliver after credential expiry |
| `provider_deadline`/`minimum_useful_lifetime` | Exact signed GATE-005 `provider_request_deadline_seconds` and `minimum_useful_post_acceptance_seconds`; a DB-time pre-send guard requires remaining lifetime to exceed their sum |
| `retention_policy_id`/`retention_policy_generation`/`retention_policy_sha256` | Immutable reference to the accepted canonical policy generation that governed issuance; policy bytes remain journaled while any row references them |
| `provider_attempt_horizon_at` | Immutable absolute DB instant computed with checked arithmetic at first claim from the bound policy's exact deadline/count/backoff/reconciliation formula; never recomputed from a later policy |
| `provider_invocations_started` | Integer `0..provider_max_http_invocations_per_attempt`; atomically increments exactly once in the final pre-I/O guard for every external HTTP call, including same-key replay/recovery calls, and a committed slot is never refunded after crash or proven prewrite failure |
| `next_backoff_index`/`next_attempt_at` | Nullable together. After invocation number `k=provider_invocations_started` returns a retryable/replayable nonterminal outcome, they are set only when `k < provider_max_http_invocations_per_attempt`, with `next_backoff_index=k-1` and `next_attempt_at=outcome_db_time + provider_retry_backoff_schedule_seconds[k-1]`; no schedule element is read after the final allowed invocation |
| `state` | `pending`, `leased`, `retryable`, `delivery_unknown`, `sent`, `reconciled_no_send`, or `expired`; the last three are terminal and no unlisted/dead/processing state exists |
| `provider_transaction_id` | Immutable ASCII `ever-now-tx-v1.` plus canonical base64url-no-pad of `SHA-256("ever-now-novu-transaction-v1" || 0x00 || installation_id_raw16 || provider_environment_sha256_raw32 || credential_ulid_raw16)`; DB UNIQUE and <=255 bytes |
| `provider_attempt_key`/`provider_request_format_version`/`provider_request_digest` | Immutable ASCII `ever-now-attempt-v1.` plus canonical base64url-no-pad of `SHA-256("ever-now-novu-attempt-v1" || 0x00 || installation_id_raw16 || provider_environment_sha256_raw32 || attempt_ulid_raw16)`; DB UNIQUE, <=255-byte HTTP `Idempotency-Key`, exact `novu-trigger-json-v1`, and immutable SHA-256 of request bytes; only replay of that ambiguous/in-progress attempt reuses the exact key/body |
| `novu_subscriber_id` | Immutable DB-UNIQUE ASCII `ever-now-sub-v1.` plus canonical base64url-no-pad of `SHA-256("ever-now-novu-subscriber-v1" || 0x00 || installation_id_raw16 || provider_environment_sha256_raw32 || credential_ulid_raw16)`; mapped to exactly this credential/recipient digest and never reused with a stale hosted address |
| `provider_receipt` | Durable redacted projection: Novu transaction id, e-mail message id/status, `providerId=resend`, recipient-HMAC-match result, and optional normalized Resend lifecycle status; no recipient/payload/content |
| `sent_at` | One durable reconciled/adopted success marker |
| `resolution_kind`/`resolution_evidence` | Automatic worker `provider_accepted`, `provider_definite_nonacceptance`, pre-I/O `expired_before_send`, migration-only pre-provider `legacy_migration_suppressed_invalid`, or DB-expiry `unknown_at_expiry`; provider resolutions require the exact redacted transaction/attempt/cached-error or terminal message-status fact, while legacy suppression stores only the fixed validation-reason code and migration/version identity, never content, provider evidence, a bare operator assertion, or a new attempt key |
| `resolved_by_component`/`resolved_at` | Fixed worker version/capability id and database time for automatic reconciliation/expiry; no user-controlled actor |
| `redacted_at` | Credential payload removed after send/expiry per GATE-005 retention |

The production sender is the existing `Notifier` port bound at composition to
`ever-now-plugin-notifications-novu`, hosted Novu, exact email-only/critical/non-suppressible
`auth-magic-link-v1`, and the active primary Resend integration. It has no digest, delay, preference,
unsubscribe, in-app, push, chat, or webhook step, and no direct Resend bypass. Launch readiness for
Feature 007 requires this path to prove idempotency, expiry refusal, retry/failure, actual recipient,
and observability. The signed retention policy fixes positive `provider_request_deadline_seconds`,
`minimum_useful_post_acceptance_seconds`, `provider_reconciliation_horizon_seconds`, a maximum HTTP
invocation count, and an exact backoff array whose length is one less than that count. Its
`provider_attempt_horizon_seconds` MUST equal
`count * request_deadline + sum(backoff) + reconciliation_horizon`, with checked arithmetic. The
attempt begins at first eligible claim and no invocation/reconciliation may begin at or beyond that
DB-time horizon. Novu API idempotency must be enabled; its 24-hour completed/error cache and the
billing-tier transaction-id retention must each be at least the full attempt horizon. The usable link
interval MUST be strictly greater than `request_deadline + minimum_useful_post_acceptance`, and every
actual invocation repeats that remaining-life guard. A same-attempt-key/different-
body 422 fails closed; an in-progress 409 follows `Retry-After` and exact-attempt replay/reconciliation.
A deterministic transaction/attempt collision against a different credential, recipient digest, attempt,
or request digest aborts before `provider_started` as integrity failure; it never retries with random or
version-shifted bytes. The same rule applies to subscriber-id collision or changed recipient mapping.
Migration/catalog tests require immutable UNIQUE constraints, and fixed cross-
recipient/restart/version vectors prove one logical identity cannot reconcile another.
A definitive Novu error is cached longer than the credential and becomes terminal no-send; it never
creates a second HTTP attempt key for that credential. An ambiguous provider
timeout is reconciled/adopted by exact transaction/message state and receipt; if no authoritative
reconciliation exists, the row enters `delivery_unknown` and is not blind-retried. From that
state, only the worker may automatically attach provider-authoritative proof for the exact logical
transaction/attempt. Accepted proof sets `sent`/`provider_accepted`; authoritative cached-error or
terminal non-acceptance sets `reconciled_no_send`/`provider_definite_nonacceptance`. Both transitions
link the immutable attempt journal, store only redacted evidence plus DB time/component capability,
verify the recipient HMAC when a provider recipient exists, redact terminal credential bytes, and retain
the non-content attempt/evidence fact through GATE-005's audit bound. Feature 007 exposes no HTTP, CLI,
or direct-SQL manual resolution path; staff authorization remains a separate gated feature, and a human
assertion cannot create another attempt.
If no resolution exists at DB token expiry, one atomic transition sets state `expired`,
`resolution_kind=unknown_at_expiry`, redacts HPKE/local/provider credential material, and retains only
the non-content receipt/attempt fact for GATE-005's bounded audit duration.

Policy rotation never changes a live credential's invocation count/next schedule, absolute horizon, useful-life
guard, or cleanup meaning. The append-only policy journal retains the exact canonical non-secret policy
bytes and prevents retirement while an outbox/attempt/backup/key reference exists. New policy generations
apply only to newly issued rows; widening an existing row is forbidden, and shortening/remapping a live
row requires a separate approved migration with no credential loss. Rotation-mid-attempt/restart
tests prove the original policy digest and next retry remain stable.

The invocation state machine is exact and one-based at the I/O boundary. Let `n` be the locked
`provider_invocations_started` value before a call. The final guard may start a call only for
`0 <= n < count`; in the same transaction it writes `n+1`, clears the due retry fields, and commits
`provider_started`. That committed value consumes one slot even if the process then crashes before the
socket write, because absence of a provider call is not safely knowable after the guard commit. A new call
after restart, including an exact-key/body replay, consumes a new slot. If invocation number `k=n+1`
has a retryable or ambiguous-replay outcome and `k < count`, one DB-time transition schedules array
element `backoff[k-1]`; if `k == count`, it performs no array access and permits only authoritative
reconciliation until the absolute horizon or DB credential expiry. Count `1` therefore requires an empty
array and permits exactly one external call. No DNS/connect/TLS/proven-prewrite, partial/full-write,
timeout, crash, 409, 429, or 5xx path can reset/decrement the count or make an unbounded tight loop.

The private synthetic sink is the deterministic CI transport, not proof of hosted Novu/Resend.
Release evidence separately uses an operator-controlled synthetic inbox. It records only secret-safe
candidate/Novu-region/environment/workflow/integration/Resend fingerprints, stable idempotency-key hash,
redacted transaction/message receipt, database state/time, exactly-one still-live inbox arrival/time,
SPF/DKIM/warm-up posture, and zero scanner findings; credential/message content never enters logs or
uploaded evidence. Evidence uses the adapter's redacted receipt and does not query Activity Feed
payload/content. GATE-005 governs Novu/Resend access, region, request/subscriber/message retention,
and deletion/purge because hosted state contains recipient, payload, workflow execution, and content.

`novu-trigger-json-v1` is UTF-8 without BOM, whitespace, or trailing newline and has this exact member
order and punctuation (each metavalue is one JSON string):

```text
{"name":"auth-magic-link-v1","to":{"subscriberId":S,"email":E},"payload":{"loginUrl":L},"transactionId":T}
```

`S`, `E`, `L`, and `T` use one retained serializer: quote/backslash/control bytes are escaped as
`\"`, `\\`, `\b`, `\f`, `\n`, `\r`, `\t`, or lowercase `\u00xx`; all other valid Unicode scalar
values are emitted as their shortest UTF-8 and `/` is never escaped. For v1 all four source values are
already canonical ASCII. The attempt persists the format version and digest, not plaintext request
bytes. After restart/deploy it reconstructs `S/T` from persisted ids, `E` only after recipient-HMAC
verification, and `L` only after HPKE open/origin+token validation; it constant-time compares SHA-256
of the reconstructed bytes before I/O. Unknown format, digest mismatch, or missing serializer
quarantines with no provider call. Every serializer version remains executable while a live/unknown
attempt references it; cross-version crash replay must reproduce the original bytes exactly.

Immediately before any external call, the worker re-enters a transaction and uses the shared prefix:
same-browser binding advisory lock, token hashes ascending, outbox ids ascending, attempt ids ascending;
cross-device omits binding and starts at token. It then re-reads supersession, lease, and terminal/
resolution state. Only
after every lock wait does it sample one `clock_timestamp()`. It may atomically mark that exact attempt
`provider_started`, commit, and begin I/O with the committed attempt key/body only when the row is still
eligible, remaining lifetime is strictly greater than the signed provider request deadline plus signed
minimum useful post-acceptance lifetime, `provider_invocations_started <` the signed maximum, `db_now`
is before the attempt's signed-derived absolute horizon, and any scheduled `next_attempt_at` is due with
its index exactly `provider_invocations_started-1`. In the same transaction it increments
`provider_invocations_started`, clears the due retry fields, and commits `provider_started`; the request
deadline itself ends before expiry. Otherwise it
atomically marks the row expired/no-send. Reversed-order expiry/supersession barriers prove neither can
linearize between the final recheck and `provider_started`, and a sender delayed on a lock cannot use
pre-wait state/time. Application time, lease acquisition time, and an already-decrypted payload cannot
bypass this final guard.

The public/API issuer necessarily sees the one new raw link while creating it, but receives only the
delivery public key plus the active recipient-digest key. It performs RFC 9180 Base-mode setup with
fresh OS randomness, seals with the fixed suite/info/AAD above, discards raw link and sender context,
and inserts through a seal-only DB
boundary. Its DB role has no SELECT privilege on encapsulated-key/ciphertext columns. Only the
delivery role holds the private key and may select/open; a compromised issuer cannot decrypt queued
history. Fixed known-answer/parser vectors plus tamper-each-AAD-field, wrong-key, malformed-length,
unknown-version/suite, repeated-encapsulation uniqueness, and K1→K2→K3 retained-key controls are
required. No parse/decrypt error falls back to legacy plaintext.

Before open or send, the delivery process parses canonical `to_email`, selects the persisted
`recipient_digest_key_id`, recomputes
`HMAC-SHA256(key, ASCII("ever-now-mail-recipient-v1") || 0x00 || canonical_email_utf8)`, and constant-time compares it
with `recipient_digest`. It then reconstructs HPKE AAD from the persisted digest. Address parse failure,
missing/reused/retired key, or mismatch quarantines the row and starts no provider call. Recipient-
digest keys are retained and non-reusable while any unredacted row references them, parallel to HPKE
private-key retention; ordinary/support roles receive neither set. The Novu trigger uses a fresh
opaque per-credential subscriber id plus this just-verified canonical address. Reconciliation
recomputes the recipient HMAC from the actual returned Novu e-mail message recipient and must match
the persisted digest before adoption; a stale or different hosted subscriber address quarantines.

After HPKE open, the worker parses only the fixed plaintext grammar above, requires the AAD posture and
origin plus plaintext origin to equal the current validated canonical web origin. Deployed posture is
HTTPS; exact official local compose alone permits HTTP host `localhost`, `127.0.0.1`, or `[::1]` with
an optional decimal port. `canonical_web_origin_ascii` is exact `origin-v1`: 9..914 ASCII bytes,
lowercase `http|https` plus `://`, canonical host, and optional canonical nondefault port only. It rejects
whitespace/control/non-ASCII, percent escapes, userinfo, any path/slash/query/fragment, trailing DNS dot,
uppercase DNS/scheme, default/leading-zero/out-of-range ports, non-shortest IPv4, and non-bracketed or
non-RFC-5952 IPv6. DNS is 1..253 ASCII bytes of dot-separated 1..63-byte lowercase labels that
start/end alphanumeric and otherwise contain lowercase alphanumeric or interior `-`; IPv4 uses four
shortest 0..255 decimals; IPv6 uses bracketed lowercase RFC-5952 (local only exact `[::1]`); default
443/80 has no port. The configured bytes must equal reconstructed bytes, and one shared versioned vector
fixture makes Rust and Node produce identical posture byte/u16 length/origin bytes. The 914-byte maximum
plus fixed 20-byte suffix and 64-byte bearer is exactly the RFC-5322 998-octet unfurled 7bit body-line
limit; 915 fails readiness and no delivery path may fold/re-encode it. Every other
HTTP/non-loopback origin fails readiness. It hashes the exact 64 lowercase-hex token
and constant-time compares it with `credential_token_hash`, then constructs the one permitted link
without encoding/extras. Unknown version, invalid origin/token, hash mismatch, extra bytes, or parser
ambiguity quarantines and starts no provider call.

After `credential_payload_policy` activation, the plaintext legacy inventory is stable. The only v1
subject is exact ASCII `Your Ever Now sign-in link`. A legacy row
is structurally valid only when: its canonical recipient equals the referenced live login-token row's
canonical address; subject is the exact v1 login subject; body contains exactly one line equal to
`approved_origin || /login/verify?token= || lowercase_hex64` and no other URL/token-shaped value; the
extracted token hashes to that row's stored canonical hash; and DB time is before the unchanged token
expiry. A restricted migration role may HPKE-seal exact v1 origin+token plaintext with fresh RFC-9180
encapsulation and replace `body` with the fixed non-secret placeholder in one transaction. Expired rows
become terminal `expired`/`expired_before_send` only at DB expiry. Malformed, ambiguous, wrong-origin,
mismatched, or otherwise unconvertible rows that have never crossed `provider_started` become terminal
`reconciled_no_send`/`legacy_migration_suppressed_invalid`, store only a fixed non-content validation-
reason code plus migration/version identity, create no delivery-attempt row, and never claim provider
acceptance or non-acceptance evidence. Both classes are redacted without send. The DB CHECK permits
`legacy_migration_suppressed_invalid` only for the migration-owned pre-provider transition and forbids it
when any provider transaction, attempt, or receipt exists. The migration prints no address/token, does not extend expiry, and must prove
zero plaintext credential rows before release/key/delivery cutover.

### Local compose secret bundle

The official app entrypoint, before any local login can be issued, creates one installation-scoped
`local-secrets-v1` bundle under a dedicated persistent host mount. It contains the admission digest
key, request-binding-grant HMAC key, private-web-caller key, X25519 HPKE pair, recipient-HMAC key,
AES-256 web-intent key, one 32-byte OS-CSPRNG installation
nonce, and independent PostgreSQL
bootstrap/migrator/issuer/delivery passwords (32 OS-CSPRNG bytes each, encoded as exact
43-byte base64url-without-padding files), plus immutable manifest ids
`local-v1-{admission,binding,private-caller,hpke,recipient,intent}-1`, `local-v1-installation-nonce-1`, and
`local-v1-db-{bootstrap,migration,issuer,delivery}-1`.
The root is 0700 and every secret/manifest file is 0600.
The immutable manifest enumerates the exact regular-file name, purpose/type, byte length, and SHA-256:
32-byte admission key, 32-byte binding-grant key, 32-byte private-web-caller key, 32-byte X25519 private key,
derived 32-byte X25519 public key, 32-byte recipient
key, 32-byte intent key, exact regular file `installation-nonce.b64u` with 43 canonical
base64url-without-padding ASCII bytes decoding to the 32-byte nonce, and four 43-byte DB password files;
validation re-derives the public key to prove pair consistency. Exact `bundle_nonce_digest` is 32 raw
bytes `SHA-256(ASCII("ever-now-local-installation-v1") || 0x00 || decoded_installation_nonce32)`; only that
digest, never the nonce, is stored in installation/legacy-transition rows. One create-new/no-follow
  advisory lock on one persistent validated no-follow 0600 regular lock file, one deterministic temp
  basename per final purpose/generation (never a new retry name), same-directory temporary files,
file fsync, atomic no-replace publication
(`renameat2(..., RENAME_NOREPLACE)` where supported or an exact safe same-filesystem link/unlink
equivalent), manifest-last publication with the same primitive, and directory fsync make first boot
concurrency-safe. Lock ownership is kernel-released `flock`/OFD state, never a PID/time/path-deletion
heuristic; losers wait only a bounded interval and recheck manifest/temp/DB state after acquisition.
  Link/unlink fallback recovery requires final+temp to be the same inode/hash before unlinking only the
  exact temp link and fsyncing the directory; otherwise readiness fails. `EEXIST` adopts only a no-follow regular file with exact owner/mode/length/hash;
mismatch fails without overwrite. Other starters wait, then validate and
reuse the same complete bundle; partial, missing-after-use, replaced, wrong-owner/mode, or symlinked
state fails readiness and never silently regenerates.

Generation 1 is immutable bootstrap state, not a permanent one-slot ring. Later admission, binding-grant,
private-web-caller, HPKE,
recipient-digest, and intent rotations publish append-only key files plus immutable
`keyring-manifest-g<generation>.json` files with unique `local-v1-{purpose}-{generation}` ids; the
installation nonce and DB passwords stay in the base manifest. A DB-owned `local_keyring_transition`
is the cross-resource journal:

| Field | Rule |
|---|---|
| `transition_id`/`generation` | Immutable ULID plus monotonically increasing installation generation; never reused |
| `state` | `preparing`, `files_published`, `capability_ready`, `active`, `failed`, `abandoned`, or `retired`; one nonterminal transition at a time |
| `prior_heads` | Exact admission active/previous, request-binding active plus every retained live-grant key, private-web-caller active/previous, and intent/HPKE/recipient active+retained ids/generations/fingerprints observed under the DB lock |
| `candidate_entries`/`manifest_digest` | Non-secret exact purposes, ids, generations, domain-separated fingerprints, filenames, lengths, and immutable generation-manifest SHA-256 |
| `required_capability` | Non-secret process generation/version every affected issuer/web/delivery instance must prove after loading candidate plus retained keys |
| `prepared_at`/`activated_at`/`retired_at` | PostgreSQL instants; null until the corresponding transition |
| `failure_class`/`tombstone` | Non-secret recovery/audit data only; no key bytes/path contents |

Under the same filesystem advisory lock, the controller generates candidate bytes in memory, locks the journal/head/high-water rows, rejects
ring overflow/reuse/concurrent transition, and commits `preparing` with exact fingerprints and manifest
digest before filesystem publication. It create-new/no-follow publishes each key and the generation
manifest last with atomic-no-replace plus file/directory fsync. A crash before publication leaves old
heads authoritative; missing files may fail/abandon that generation but never recreate its id. An exact
manifest resumes the prepared record; catalogued failed/abandoned candidates are tolerated but never
projected, while unmanifested files or a manifest lacking the exact DB record fail readiness.
After every affected process proves it loaded the candidate and all DB-required retained keys, one DB
transaction rechecks every prior head and fingerprint, advances the relevant active/previous/retained
sets, and marks active. Admission permits only its one conservative bridge; request-binding retains every
key that can authenticate a live grant until its maximum DB expiry; private-web-caller retains exactly active
plus previous through the declared overlap and refuses a third activation until previous has no admitted
in-flight caller; intent/HPKE/recipient rings may advance again only within bounds while every possibly-live/
referenced key remains. Missing files
after DB activation fail the affected process. Pre-activation rollback abandons the candidate;
post-activation rollback is a new transition that keeps all referenced keys and never overwrites a
file/id. Retirement/purge requires the relevant DB-time horizon or maximum intent expiry, zero live
references, an append-only tombstone, and GATE-005 authorization. This journal, not directory order or
"latest" filename, selects keys after restart.

Postgres waits for the published manifest and receives only its bootstrap-password file; it is not
host-published by default (diagnostic exposure is loopback-only). A one-shot bootstrap UID connects
after readiness, creates `ever_now_migrator NOINHERIT`, `ever_now_auth_owner NOLOGIN`, issuer, and delivery
with fixed role identifiers plus a temporary bootstrap-owned function that receives each exact-
base64url43 password as a bound value and server-side quotes it through `format('%L', ...)` for utility
role DDL, then is revoked/dropped; client/shell/SQL interpolation is forbidden. It grants only migrator `SET ROLE` membership in the owner, runs migrations
through explicit owner role, then removes bootstrap/migrator file projections before runtime.
There is no checked-in/default `ever_now` password or secret DB URL/password environment variable. The app
reads secret files and projects only the exact purpose set. Issuer/API receives admission active/previous,
request-binding active plus every retained live-grant MAC key, private-web-caller active/previous accept
keys, active HPKE public seal material, active recipient-digest key, and issuer DB credentials. Web receives
the private-web-caller active caller credential plus the intent active/retained ring, but no binding MAC,
admission, recipient, HPKE-private, or delivery key. Delivery receives HPKE private retained keys, recipient
keys required by referenced rows, and delivery DB credentials, but no caller/admission/binding/intent key.
The one-shot migrator receives only migration DB material after bootstrap handoff. API must accept the new
private-caller generation before web switches its caller credential, retain previous through the bounded
in-flight drain, and refuse forbidden/partial/cross-process projections. Each process runs as a distinct non-root UID and receives
only read-only mount/ACL projections, with no shared privileged group or DAC-bypass capability; negative
open tests enforce every forbidden edge. Keys and files never enter stdout/log/evidence. If no manifest
was published and the database proves zero credential state, startup may remove only its known temp
names and retry. Manifest-present missing/mismatched material, or any no-manifest state after credential
state exists, fails for explicit recovery rather than silently replacing keys. This
bootstrap is enabled only for the exact official loopback compose posture. A public/non-loopback
deployment refuses local bootstrap and requires approved external secret-file injection with the same
role separation. Readiness verifies effective web/API/proxy listeners and Compose publications are
canonical loopback only; wildcard/nonloopback/interface binds or reachability from a sibling container/
nonloopback interface fail. `EVER_NOW_WEB_URL=localhost` or DNS resolution is not proof. Restart,
simultaneous first start, crash before/after manifest commit, lost file,
partial file, wrong mode/owner, replacement, and public-autobootstrap tests are required.

For an existing official volume whose legacy admin password predates the bundle, startup remains
closed until the backup/rehearsal/restore-point gate and writer pause are proven. The operator projects
that current credential only as a one-time 0600 local/approved-external import file to the bootstrap
UID. Before mutation it must authenticate and match the expected database/catalog identity. Under the
global migration lock, the legacy session creates the new principals, transfers owned objects to
`ever_now_auth_owner`, and records `legacy_admin_transition(status='pending', legacy_role,
bundle_nonce_digest, started_at)` without secret material. A second connection must authenticate using
the generated bootstrap password and verify the new grants; only then does it make the preserved
legacy role `NOLOGIN`, revoke every membership path to it, and enumerate/terminate every
`pg_stat_activity` backend whose stable session-user role OID is the legacy role—including the import
session—then requery to zero. It also proves `max_prepared_transactions=0` or enumerates
`pg_prepared_xacts`, attributes each prepared transaction to the legacy/admin/runtime writer identities,
and refuses while any such or unexplained pre-drain transaction remains. Both backend and prepared-xact
inventories are repeated after the drain barrier and immediately before `hpke_required`; terminating a
backend is not proof that its prepared plaintext write cannot later commit. A survivor/reappearance or
unresolved prepared transaction keeps transition pending and runtime stopped; only zero eligible
backends/prepared transactions permits completion and import unmount.
Missing/wrong import, second-connection failure, identity mismatch, or a writer race leaves the old
authority unchanged and launch closed. This path always enters full drain; it can never assert pristine
provenance. Before irreversible redaction, rollback through generated bootstrap authority may re-enable
the legacy role according to the recorded plan.

### Local self-host credential maildrop

The compose-default `notifications-maildrop` adapter is part of the app/worker image and adds no
service. Its configured root is a dedicated host-mounted directory created/validated as mode 0700;
the official compose mounts it only into the mail worker, with the local host operator as the intended
reader. Canonical `.eml` bytes are deterministic from persisted fields (including persisted DB time,
never runtime wall time). `ever-now-maildrop-eml-v1` is ASCII/UTF-8, CRLF only, no folding/BOM/extra bytes,
and exact lines: `From: Ever Now <no-reply@localhost>`, `To: {canonical_email}`, `Subject: Your Ever Now sign-in
link`, `Message-ID: <{canonical_credential_ulid}@ever_now.local>`, `MIME-Version: 1.0`, `Content-Type:
text/plain; charset=utf-8`, `Content-Transfer-Encoding: 7bit`, empty line, sole canonical login link,
  then one final CRLF. Before filesystem I/O, the attempt journal durably records the final
  `<credential_ulid>.eml` basename, one deterministic per-attempt temp basename, format version, and
  SHA-256 of those exact bytes. Native unnamed `O_TMPFILE` is preferred; the named fallback always reuses
  that one journaled temp. After restart it
reconstructs from the stored credential id, HMAC-verified recipient, and HPKE-validated link using the
retained serializer and constant-time verifies the digest. Unknown/changed version or byte drift
quarantines; plaintext message bytes are not otherwise persisted. Linux delivery opens relative to the
  validated directory with no-follow/exclusive semantics, writes a mode-0600 temporary regular file,
  and fsyncs it. It then locks/rechecks binding->token->outbox->attempt plus lease/terminal state, samples DB time
  after waits, and commits exact local-attempt `provider_started`; only then does it publish with the same atomic no-replace primitive, and fsyncs the directory before recording
the DB receipt. `EEXIST`/crash recovery adopts a pre-existing final only if no-follow stat proves the
expected regular-file owner/mode and constant-time byte hash match; otherwise collision/mismatch
quarantines without read-as-content, overwrite, or second filename. A barrier control creates the final
immediately before publish and proves the contender cannot replace it; the bundle manifest has the
  analogous last-moment collision control. Slow-fsync expiry discards/unlinks only the exact journaled
  temp under the directory lock and fsyncs the directory before terminal expired/no-send. Repeated crash-
  after-write/before-publish leaves at most that single known temp. If link/unlink fallback crashes after
  final link but before temp unlink, restart requires same inode/hash, unlinks only the journaled temp link,
  fsyncs, and adopts final; mismatch quarantines. No untracked credential temp is cleanup-eligible.

The filename, process logs, and receipt contain no recipient or token. File bytes are credential
material, so the adapter refuses symlinks, path traversal, pre-existing/non-owned/wrong-mode roots,
non-local/public posture, and official-compose exposure to another container; it never writes stdout
or serves HTTP. A DB receipt records only credential id, basename hash, byte hash, and DB time.
GATE-005 cleanup removes an expired final only after the corresponding DB credential becomes
terminal/redacted, preserving pending/unknown facts.

### Entity: `mail_delivery_attempt`

| Field | Rule |
|---|---|
| `attempt_id` | Stable id; one journal row before any provider call |
| `outbox_id` | Nullable FK to credential mail row, `ON DELETE SET NULL`; required while the attempt or credential is nonterminal/unredacted |
| `credential_correlation_digest` | Exact 32-byte `ever-now-mail-correlation-v1` digest below; populated before detaching the parent and retained only as non-content audit correlation |
| `provider_transaction_id` | Exact immutable DB-UNIQUE `ever-now-tx-v1.<base64url43>` derivation above, matching the parent credential |
| `provider_attempt_key`/`request_format_version`/`request_digest` | Exact immutable DB-UNIQUE `ever-now-attempt-v1.<base64url43>` derivation above, `novu-trigger-json-v1`, and exact byte digest; exact reconstructed reuse only while ambiguous/in-progress. Local attempts instead store `ever-now-maildrop-eml-v1` plus final basename and exact-byte digest |
| `retention_policy_id`/`generation`/`sha256` | Immutable reference matching the parent outbox policy; survives parent detachment and keeps the exact canonical policy journal row retained |
| `attempt_horizon_at`/`provider_invocations_started` | Immutable absolute DB horizon plus exact monotonic `0..count` number of committed external-call starts; never decremented/refunded |
| `next_backoff_index`/`next_attempt_at` | Nullable together; after invocation number `k<count`, exact zero-based index `k-1` and DB outcome time plus the signed array element; null after the final invocation and no out-of-range access |
| `state` | `claimed`, `provider_started`, `retryable`, `accepted`, `reconciled_no_send`, `delivery_unknown`, or `expired`; accepted/no-send/expired are terminal, and provider config/422/cached definite non-acceptance enters `reconciled_no_send` rather than a separate failure state |
| `lease_owner`/`lease_expires_at` | Bounded claim; restart may adopt only after expiry |
| `started_at`/`finished_at` | Database time |
| `provider_receipt`/`error_class` | Redacted Novu transaction/message/status/provider receipt or non-secret classification; never raw response containing recipient/payload/content |
| `write_boundary` | `not_started`, `proven_prewrite`, or `may_have_written`; moves to `may_have_written` immediately before invoking the request writer and never moves backward unless the adapter proves the writer was never invoked |

While `outbox_id` is attached, the outbox and attempt copies of policy id/generation/digest, horizon,
`provider_invocations_started`, `next_backoff_index`, and `next_attempt_at` are equality-constrained and
updated in the same transaction. Detachment retains the attempt copy; disagreement fails the final guard
rather than choosing one counter or schedule.

The worker claims with a transactional lease (for example `FOR UPDATE SKIP LOCKED`) and commits the
attempt journal before external I/O. Crash before `provider_started` may replay the same attempt key/body
only after retained-version reconstruction and constant-time digest match;
crash after start must reconcile by key/receipt to exact accepted or authoritative non-acceptance proof,
or quarantine `delivery_unknown`. A terminal attempt links the matching outbox resolution, redacts any
credential bytes, and retains only GATE-005-bounded non-content evidence. Ordinary
workers cannot decrypt after expiry/redaction. Delivery unwrap keys use one active seal/decrypt key
plus a decrypt-only retained set keyed by immutable id. Introducing K3 while K1 rows remain live keeps
K1 in that set; retiring or reusing a key id is blocked while any non-redacted HPKE row references it.

External transport outcomes are deterministic:

| Boundary/outcome | Required transition |
|---|---|
| DNS/connect/TLS fails before request-writer invocation | `proven_prewrite`; retry the same journaled key/body only |
| Request writer invoked; partial/full write, timeout, EOF, cancellation, proxy 5xx, invalid/missing response | `may_have_written`; exact-key/body reconcile/replay or `delivery_unknown`, never a new key |
| Valid 2xx plus exact receipt/identity | `accepted`/`provider_accepted` |
| Novu 409 in progress | Honor validated `Retry-After`; reconcile/replay same key/body |
| 401/403/config error or 422/idempotency-body mismatch | Authoritative definite non-acceptance plus readiness/config failure; no resend |
| Echoed cached error or provider-documented terminal no-workflow status | `reconciled_no_send`/`provider_definite_nonacceptance` |
| 429/5xx | Terminal only with provider-authoritative cached/non-acceptance proof; otherwise same-key ambiguity path |

Fault injection covers before connect/writer, partial write, full write before response, timeout/EOF,
409/422/429/5xx/cached error, invalid receipt, and crash boundaries. No transport ambiguity allocates a
new attempt key.

GATE-005 durations are independent but cleanup has an exact dependency order. A login token may be
removed first because the outbox persists `credential_token_hash`; its `mail_outbox_id` uses `ON DELETE
SET NULL` only when the outbox is later removed. An attempt may be removed after its audit bound without
removing the outbox. An outbox may never be removed while it is pending/leased/retryable/`delivery_unknown`,
contains credential material, or has a required attached attempt. If terminal outbox retention ends
before attempt-audit retention, one transaction takes binding(if any)->token->outbox->attempt locks in
the shared order, verifies terminal/redacted state, materializes the domain-separated non-content
correlation digest, nulls both nullable FKs, and only then removes the
outbox; no cascade deletes the longer-lived fact. Cleanup resumes idempotently across each boundary.
Tests cover every relative token/outbox/attempt TTL ordering plus interruption after digest, FK detach,
and parent/child deletion.

The correlation digest is exactly
`SHA-256(ASCII("ever-now-mail-correlation-v1") || 0x00 || credential_id_ulid_raw16 || outbox_id_i64be)`.
`credential_id` MUST be the canonical 26-character ULID from the locked credential outbox row and decode
to 16 bytes; `outbox_id` MUST be the same row's positive signed BIGINT encoded as eight-byte big-endian
two's complement. The attempt column has an exact-32-byte CHECK. The terminal/redacted detach transaction
validates both immutable ids under the shared lock order, writes/constant-time-rechecks this digest, and only
then nulls FKs; retry adopts only equality. Fixed v1 vector credential bytes
`000102030405060708090a0b0c0d0e0f` and outbox id `42` (`000000000000002a`) produces
`aa3de5507a0944a37ef8de5c09df170b1c6ef3dfaabe39c6dffacd1cb5026130`; swapped endian/id, zero/negative,
truncated, cross-outbox, or changed-version inputs fail or differ.

## Value Object: `AuthPosture`

Boot-time value, not mutable database state:

```text
Compatibility: guest body identities allowed only in controlled non-public environments
Launch: every identity-bearing money write requires a live authorized account
```

Read `EVER_NOW_REQUIRE_AUTH` once with exact bytes `0`/`1`; empty, whitespace, case, `true`/`false`, `01`,
or any other value fails readiness. CI and every deployed/public process set it explicitly. Production
requires `1` and must match the closed DB `guest_write_gate` plus activation epoch; mismatch fails before
traffic. Only exact official local compose may diagnose an absent value as compatibility `0`.

## Value Object: `CredentialInput`

```text
authorization_bearer?: Secret
x_ever_now_session?: Secret
```

- Inspect raw field instances before framework normalization. Exactly zero/one `Authorization` and
  zero/one `x-ever-now-session` are permitted; duplicate equal/different instances, comma/folded lists, or
  both shapes return 400 `credential_ambiguous` before parsing/lookup.
- Neither present: guest/missing result.
- Exactly one canonical value: resolve hash. Authorization is case-insensitive ASCII `Bearer`, exactly
  one SP, then 64 lowercase hex with no surrounding whitespace; `x-ever-now-session` is exactly the token.
- One presented malformed/noncanonical value: 401; never guest.

For protected reads/writes, an exactly-one but expired/revoked/unknown credential is 401 and never
becomes guest. During the public explicit verification POST only, exactly one syntactically canonical but
unknown/expired/revoked optional credential in any permitted cookie, bearer, or `x-ever-now-session` shape
supplies no principal; a browser dead cookie is cleared, while a direct API header has no cookie to clear.
Malformed or ambiguous input fails before that exception, while the independently valid login intent may
establish a new session.

At the web edge, raw `Authorization`, `x-ever-now-session`, and physical `Cookie` fields form one combined
credential boundary. A posture session cookie plus either credential header, both headers, or any
duplicate/folded target cookie/header is 400 `credential_ambiguous` before body parsing or forwarding;
the edge never strips, overwrites, merges, or silently chooses one hop's credential. Public API requests
without a browser session cookie use the header rules above.

## Value Object: `WebMutationAdmission`

Every browser cookie-authenticated mutation is admitted before body parsing, credential lookup, or
forwarding. The edge reads the raw physical header fields and requires:

- exactly one `Origin` field/value, byte-identical after strict `origin-v1` parsing to the configured
  canonical origin; no `Referer` fallback and no trusted-forwarded-header substitution;
- absent/`null`/duplicate/comma-folded/malformed/noncanonical origin is 400 `origin_ambiguous`; an exactly
  canonical but different origin is 403 `origin_forbidden`;
- exactly one route-declared content type: `application/x-www-form-urlencoded` for no-JS form actions or
  `application/json` for JSON actions. Missing, parameterized, duplicate/folded, `text/plain`, or
  `multipart/form-data` is 400 `content_type_invalid` unless a later normative route adds it.

Failures are `private, no-store`, do not reach the API/domain transaction, and do not clear cookies except
the separate raw-credential ambiguity rule. Same-origin no-JavaScript forms therefore work without a
JavaScript-readable CSRF token while cross-origin simple forms fail on the required canonical Origin.

## Value Object: `WebVerificationIntent`

The token-bearing GET is non-mutating. It first calls the non-consuming inspect action server-side to
obtain DB-owned expiry instants and conservatively rounds up the full measured inspect round trip.
The absolute intent expiry is exactly
`min(inspected_at + configured_intent_max, token_expires_at - ceil(full_round_trip))`; it is never
formed from application/client wall time plus a duration and is rejected unless later than
`inspected_at`. Only then does the server seal the raw login token into a short-lived
encrypted/authenticated, host-only, `HttpOnly`, `Secure` on HTTPS, `SameSite=Lax` cookie scoped
only to the clean confirmation path, sets `no-store`/`no-referrer`, and redirects immediately. The
clean HTML contains no token. A deliberate same-origin POST with CSRF/origin validation unseals the
intent server-side and calls the consuming API; scanners/prefetch GETs cannot consume or mint a
session. The authenticated intent's usable absolute expiry never exceeds the login token and the cookie
is cleared on success/final failure. Physical browser eviction is best effort: response transit/queueing
can make a conservative relative `Max-Age` cookie remain stored after the DB instant, but every render/
POST rejects and clears that stale ciphertext before use.
The clean page obtains the canonical target mailbox through a non-consuming server-side token
inspection. That response includes DB-owned `inspected_at` and `token_expires_at`; the absolute DB-
derived expiry is serialized as Unix microseconds in the authenticated envelope. Cookie `Max-Age` is
derived separately and conservatively from the resulting DB interval, never by extending the absolute
expiry with web/application/client time. It may evict early; it is not proof of physical eviction by the
DB instant, while authenticated expiry plus mandatory DB re-inspection prevents use after token expiry.
The page renders the mailbox only under `private, no-store` and offers explicit continue/cancel. GATE-002
selects whether the sealed intent must also contain/match the login-request browser nonce or may be
confirmed cross-device. Cancel clears the intent and changes no token/account/session row. Deployed
boot requires an independent high-entropy sealing key ring.

The sole v1 wire format is `ever-now-web-intent-aes256gcm-v1`, implemented with Node Web Crypto
`SubtleCrypto` AES-256-GCM rather than custom cryptography or a new dependency. The cookie is
base64url without padding over:

```text
0x01 || u8(key_id_length) || key_id_utf8 || nonce12 ||
i64be(expires_at_unix_microseconds) || request_nonce_sha256 || ciphertext_and_tag16
```

Key ids are 1..64 printable ASCII bytes, the 12-byte nonce is fresh OS-CSPRNG output, and plaintext is
`u16be(token_ascii_length) || token_ascii`. The expiry and binding hash are intentionally clear header
fields so the server can reconstruct AAD before opening; authenticity comes from including those exact
parsed bytes in AAD. Exact AAD is:

```text
ASCII("ever-now-web-intent-v1") || 0x00 || 0x01 || u8(key_id_length) || key_id_utf8 ||
i64be(expires_at_unix_microseconds) || request_nonce_sha256 || origin_posture_byte ||
u16be(origin_length) || canonical_web_origin_ascii ||
u16be(path_length) || confirmation_path_ascii
```

For v1, `confirmation_path_ascii` is exactly `/login/verify`. The token-bearing landing is exactly
`/login/verify?token=<lowercase_hex64>` and immediately redirects to clean `/login/verify`. Deployed HTTPS
uses `__Host-ever_now_login_request` and `__Host-ever_now_login_intent`, both with `Secure; HttpOnly; SameSite=Lax;
Path=/` as the `__Host-` prefix requires; continuation authority uses `__Host-ever_now_continue` with the same
attributes. Exact official loopback HTTP uses `ever_now_login_request;
HttpOnly; SameSite=Lax; Path=/login` and `ever_now_login_intent; HttpOnly; SameSite=Lax; Path=/login/verify`.
Its continuation authority is `ever_now_continue; HttpOnly; SameSite=Lax; Path=/login/continue`.
The server accepts/uses the intent only on the clean confirmation routes and the request binding only in
the login/verification flow; continuation authority is accepted only on exact `/login/continue` status/
resume. It does not turn any cookie into a principal on another route.

Before cookie-library parsing on every private, confirm, inspect-forwarding, and logout path, the web
inspects all raw `Cookie` field lines. A duplicate posture-specific session, login-request, login-intent,
or continuation-authority name—deployed `__Host-ever_now_session`, `__Host-ever_now_login_request`,
`__Host-ever_now_login_intent`, `__Host-ever_now_continue`; official loopback `ever_now_session`,
`ever_now_login_request`, `ever_now_login_intent`, `ever_now_continue`—including equal/order-permuted values
across multiple/folded lines returns 400,
clears affected host-only cookies, forwards nothing, and mutates no token/account/session/domain row.
A malformed single request/intent/continuation cookie gets a generic no-store restart/neutral failure and is cleared;
a malformed single session is 401 except for the canonical-dead verification exception above.

`request_nonce_sha256` is the `login_token.request_binding_hash` bytes and is 32 zero bytes only if
GATE-002 selects cross-device mode, where the DB field and all API binding inputs are absent.
The parser validates the clear expiry shape and selected binding mode before open without trusting web
wall time. After open, on every clean render and consuming POST the server re-inspects the decrypted
token and rejects when current DB `inspected_at >= intent_expires_at` or the clear intent expiry is later
than current DB `token_expires_at`; in same-browser mode it also authenticates and canonical-parses the
complete current posture-specific login-request grant with its retained MAC key, rechecks its canonical
origin/posture and absolute DB-time expiry, extracts exactly `nonce32`, hashes only those 32 bytes, and
constant-time compares that value with both the clear binding hash and the issuance-bound DB field.
Hashing the full decoded grant is invalid. The clean page uses this re-inspect
to prove the token is still live and retrieve the current target mailbox.
The authenticated origin/path/purpose/expiry/nonce prevent cross-audience reuse. Unknown version/key,
invalid UTF-8/ASCII/length/base64, non-canonical encoding, tag failure, either DB expiry boundary, and binding-mode mismatch
fail closed with no plaintext/legacy fallback. The ring contains one active seal key and a map of
decrypt-only retained keys keyed by immutable id. A deactivated key remains until every intent it could
have sealed has passed its maximum expiry; K1→K2→K3 while K1 is live is valid only when K1 remains in
the retained set. Missing/early-retired or reused ids fail boot/readiness.
The deployed configuration has a validated maximum retained-key count; attempting another rotation
while the ring is full fails closed rather than discarding a key for a possibly live cookie.

## Audit Projection: `GuestMoneyExposure`

Read-only activation evidence grouped without PII:

| Field | Meaning |
|---|---|
| `exposure_kind` | guest-owned listing/profile, guest bid, standing round/winner, won slot, unresolved confirm/dispute, rank claim, related ledger/outbox effect |
| `count` | Number requiring GATE-003 disposition |
| `oldest_at`/`newest_at` | Range for rollout analysis |
| `disposition` | zero, proof-linked, compatibility window, cancel/refund, or unresolved |
| `evidence_sha` | Code/schema/config revision used for audit |
| `recorded_at` | DB time |

The set is generated/checked against the centralized identity-bearing route/action inventory so a
new guest-owned resource cannot be absent from cutover evidence. No row-level owner is inferred. Any
non-zero disposition mapping is a reviewed migration/runbook outside this documentation branch.

## Entity: `guest_write_gate`

One singleton row makes the launch audit stable:

| Field | Type | Meaning |
|---|---|---|
| `state` | enum | `open` or `closed`; compatibility guest money writes require `open` |
| `epoch` | bigint | Monotonic cutover generation |
| `closed_at` | timestamptz nullable | Database close instant |
| `required_writer_capability` | text | Every public writer must report/use this gate before close |
| `evidence_sha` | text | Candidate code/schema/config evidence |

Every compatibility guest identity-bearing money write locks/validates this row in the same
transaction as its domain/ledger/outbox effects. Closing the gate takes the conflicting lock and
increments the epoch. Consequently a racing write either commits before the close and is visible to
the subsequent exposure audit, or observes `closed` and writes nothing. Boot-time launch posture is
still configuration; this database gate exists to remove the compatibility-rollout TOCTOU gap.
`required_writer_capability` covers HTTP/API handlers and every timer, auction-close, settlement, retry,
and outbox/background consumer able to derive an effect from guest work. Cutover pauses new acquisition,
records each acquired job/lease with its source gate epoch, waits for every pre-epoch derivation to become
terminal or durably classified/included, and makes the final worker effect lock/recheck the gate in the
same transaction. A worker paused after acquisition but before effect cannot commit an unaudited effect
after close. Empty HTTP inflight counts or queues alone are insufficient.

## Retention Cursor/Job State

Cleanup is bounded and resumable. Whether persisted in a job table or derived by ordered keys, each
pass records/exports:

- entity, batch size, rows removed/redacted;
- oldest eligible row and remaining lag;
- last success/failure time and non-secret error class;
- policy version/retention duration.

Coverage includes expired login tokens, revoked/expired sessions, admission events/scopes, sent/
expired/reconciled-no-send credential payload redaction, terminal generic credential outbox rows, and completed/
terminal delivery-attempt journals under GATE-005's separate durations. `pending`, leased,
`retryable`, live `delivery_unknown`, and any still-live credential are never deleted by retention.
Unknown delivery automatically becomes terminal `expired`/`unknown_at_expiry` at DB token expiry;
after credential redaction its non-content fact is eligible only after GATE-005's audit duration.
Deleting a live token/session/window/delivery fact is forbidden by query predicate plus boundary
tests. Running a batch twice or resuming after interruption is harmless.

## Entity: `installation_identity`

Every database has exactly one immutable non-secret 16-byte `installation_id`. The migration runner
generates it with the OS CSPRNG while holding the global migration lock and persists it with a DB
`created_at` instant and format version `1`; fresh official installs reuse their already-generated pristine
run-id bytes, while evidence-gated upgrades generate it in the first registered feature migration. It has a
singleton CHECK, exact byte-length CHECK, no UPDATE/DELETE grant, and survives backup/restore. A missing,
second, replaced, wrong-length, or changed row fails readiness; application/provider callers cannot supply
or override it. Hosted, external-secret, and local-compose deployments all use this DB identity. Restarts
therefore reconstruct the same transaction/attempt ids, while provider-environment fingerprint plus unique
credential/attempt ULIDs separates legitimate new effects.

## Entity: `installation_provenance`

One immutable single-use row exists only for a genuinely fresh official installation. A global
`apply_all` migration session acquires the existing session advisory lock once and proves the user
catalog empty before feature bootstrap DDL. Only then may the migration runner create exact minimal
`installation_provenance` metadata plus nullable `ever_now_migrations.run_id` outside the registered chain
and record before migration one a 16-byte OS-CSPRNG run id encoded as exact 32 lowercase hex, the
versioned migration-chain digest, host secret-bundle installation-nonce digest, DB time, state
`pending`, with `fresh_initialization_consumed_at = NULL`. A database constraint permits exactly
(`pending`, NULL) or (`consumed`, non-null), and the timestamp is immutable once set. Registered migrations still commit individually,
but new nullable bookkeeping run-id fields prove which pristine chain this session applied. Before any
runtime role starts, finalization in that same still-locked session changes state to `consumed`, sets the
once-only `fresh_initialization_consumed_at` DB instant, and may atomically
initialize admission=`active` plus credential payload=`hpke_required` only if the entire expected chain
matches, every previously applied row belongs to this run, and no identity/domain/admission/outbox row,
writer capability/heartbeat/lease, or prior consumption exists. A crash/partial run is not fresh-fast-
path eligible on restart and must use normal drain (or explicit empty-volume recovery before user data).
The runtime DB role cannot insert/update the marker.
The chain digest is exactly SHA-256 of `ASCII("ever-now-migration-chain-v1") || 0x00 || u32be(set_count)`
then, in exact resolved set order, each `u16be(schema_name_length) || schema_name_ascii ||
u32be(migration_count)`, followed by that set's strictly ascending migrations as `i64be(version) ||
u16be(name_length) || name_ascii || checksum_raw8`. Schema/name are 1..255 ASCII bytes matching
`[a-z0-9_]+`; `checksum_raw8` decodes the exact canonical 16-lowercase-hex FNV-1a-64 string already
recorded by the runner. Duplicate schema/version, count/length overflow, alternate hex/order/case,
invalid bytes, or trailing data fail. A shared `ever-now-migration-chain-v1` vector file covers empty,
multi-set, ambiguous-concatenation, reorder, substitution, and run-id encoding controls.
An upgrade, separate/forged marker, marker/secret mismatch, ambiguous migration history, any pre-existing
data/writer evidence, or a second call refuses the shortcut and enters normal legacy drain/cutover.

The registered additive feature migration uses idempotent table/nullable-column guards only to
converge the two lawful paths, then validates exact types, constraints, owner, grants, and runner
contract and fails on drift. An existing or merely empty-looking upgraded database never receives this
pre-chain DDL: after the backup gate its registered migration creates/validates the same metadata with
null run ids and full-drain classification. Thus a separately inserted table, untagged predecessor, or
unexpected user object cannot manufacture fresh provenance.

## Artifact: `ever-now-migration-evidence-v1`

The production/upgrade runner has one executable entrypoint: `ever-now-migrate --evidence <absolute-path>`.
Before advisory/global lock acquisition, DDL, role/object transfer, or data mutation, it reads an exact
regular no-follow evidence file of at most 16,384 bytes plus the adjacent `<absolute-path>.sig` regular
no-follow file of at most 2,048 bytes. The normative wire schemas are
`contracts/migration-evidence.schema.json` and `contracts/migration-evidence-signature.schema.json`.
Input MUST be UTF-8 without BOM, duplicate member names, floats, or trailing bytes; every required field,
type, encoding, bound, and `additionalProperties: false` rule in those schemas is enforced. Each file's
raw bytes MUST already equal its RFC-8785 serialization, so whitespace/member-order/escape aliases fail.
Every base64url-no-pad field MUST decode to its declared exact length and then byte-equal the canonical
no-pad re-encoding; 43/86-character aliases with nonzero unused trailing bits fail. This rule also applies
to bootstrap nonce/password/private-caller files and every owner key/signature/policy signature.
Timestamps are UTC with exactly six fractional digits. The evidence digest is lowercase hex
`SHA-256(canonical_evidence_bytes)`. The adjacent envelope's base64url-no-pad signature decodes to exactly
64 Ed25519 bytes and covers
`ASCII("ever-now-migration-evidence-v1") || 0x00 || canonical_evidence_bytes`; envelope evidence digest,
trust-store generation, key id, and decoded-key fingerprint MUST match the verified inputs.
All timestamps MUST also be real Gregorian calendar instants (invalid month/day/leap-second combinations
fail), `database.system_identifier` MUST parse as unsigned 64-bit decimal without leading zero, and every
JSON numeric count is limited to the RFC-8785/ECMAScript safe-integer maximum 9007199254740991. Fixed
month-end/leap-year/u64/safe-integer/canonicalization vectors are shared by signer and runner.
`inventory.digest_version` is exactly `ever-now-migration-inventory-v1`; `inventory.sha256` is lowercase
`SHA-256(ASCII("ever-now-migration-inventory-v1") || 0x00 || RFC8785(inventory.counts))`. It never hashes
the enclosing inventory object or its own digest. The runner recomputes the exact counts object and this
digest under lock; shared fixed/count-order/tamper/version vectors prevent alternate encodings.
The restore control's `scanner_result_sha256` is
`SHA-256(ASCII("ever-now-migration-secret-scan-result-v1") || 0x00 || RFC8785({scanner_version,
scanner_config_sha256,scan_finished_at,secret_canary_detected,secret_canary_exported_value_count}))`
using those exact schema member names in RFC-8785 order. `scan_finished_at` MUST equal the rehearsal
`finished_at`, detection is true, exported-value count is zero, and no canary/raw finding is present.

Approval trust comes only from the immutable release-controlled fixed path
`/etc/ever-now/migration-owner-trust-v1.json`, never the evidence directory, CLI, environment, database,
migration credentials, or a caller-supplied key. Its exact wire schema is
`contracts/migration-owner-trust.schema.json`; raw bytes are RFC-8785 canonical and at most 32,768 bytes.
The release binary embeds the Ed25519 root public key, its lowercase SHA-256 fingerprint, and a minimum
trust-store generation. `root_signature_b64u` is exactly 64 decoded Ed25519 bytes over
`ASCII("ever-now-migration-owner-trust-v1") || 0x00 || RFC8785(store object with root_signature_b64u omitted)`.
The store root fingerprint MUST equal the compiled fingerprint; every approval public key is exactly
32 decoded bytes and its listed SHA-256 MUST match. Evidence requires an `active` unique key id whose
validity contains both `owner.approved_at` and current locked DB time; revoked is always invalid.
Store/key/policy instants are calendar-valid, every key has `not_before < not_after`, and the retention
policy `issued_at` plus the current locked DB time MUST both lie in its signing key's half-open validity
interval. Thus an expired-but-still-labelled-active key cannot approve a new or currently accepted policy;
readiness requires an additive trust/policy rotation instead.
Rotation is additive: generation increments by one, `previous_trust_store_sha256` equals the preceding
canonical-store digest, overlapping active keys are allowed, and revocation is explicit. Under the global
lock, a normalized append-only journal records every accepted generation/digest and every key id with its
immutable public-key fingerprint, validity interval, and status history. A later store MUST contain every
previous key id with identical key/validity bytes; the only status transition is `active` to `revoked`,
and a revoked key can never disappear or reactivate. `UNIQUE(generation)`, `UNIQUE(store_sha256)`, and
the immutable key-id row reject same-generation replacement, fork, omission, id/fingerprint reuse, or
history rewriting even when a new file is correctly root-signed. The compiled minimum plus this full
journal—not only a current/prior high-water—rejects downgrade and self-supplied keys; changing the root
requires a new release.

The authoritative GATE-005 decision is a separate release-controlled fixed-path
`/etc/ever-now/ever-now-retention-policy-v1.json`, never a value supplied by evidence/CLI/environment/database.
It is at most 16,384 canonical bytes and conforms exactly to `contracts/retention-policy.schema.json`.
Its `signature_b64u` covers
`ASCII("ever-now-retention-policy-v1") || 0x00 || RFC8785(policy object with signature_b64u omitted)` using
the named active non-revoked approval key from the verified owner trust store; key fingerprint must match.
`policy_sha256` is lowercase `SHA-256` of the complete canonical policy bytes. Rotation increments
generation by one, chains `previous_policy_sha256`, never reuses policy id, and is accepted only through
the fixed release projection. Under the same global lock, an append-only journal stores every policy
generation/digest and a `UNIQUE(policy_id)` history row; a new generation must extend the immediately
prior digest and introduce an id absent from all history. This rejects later id reuse, downgrade,
replacement, fork, invalid signature, or caller substitution rather than remembering only the latest
high-water. The evidence policy id/digest/
backup maximum MUST exactly equal this artifact. Its explicit durations and cookie terminal policy are
the GATE-005 outputs, including the separate identity-continuation resume-capability TTL; binding/intent/
continuation-envelope/HPKE/recipient key retention is derived as at least the maximum live
reference horizon and constrained by `maximum_retained_key_count` without premature eviction.
The same signed artifact binds provider region/environment fingerprint, exact workflow/integration/e-mail-
only channel, typed `runtime_delivery` and `audit_controller` role fingerprints with their own exact
capability sets, and separate API-request,
idempotency, subscriber, transaction, notification, message-content, and activity-event retention plus
the exact request deadline, same-attempt invocation/backoff/reconciliation bounds, derived attempt horizon,
and minimum useful post-acceptance interval. `provider_attempt_horizon_seconds` MUST equal the checked
formula above; provider idempotency and transaction retention MUST each be at least that horizon, while
`link_ttl_seconds` and the request-binding-clamped usable interval MUST both permit a strict deadline-plus-
useful-lifetime guard. `provider_content_max_age_seconds` MUST equal the maximum of request,
notification, and message-content retention; `provider_activity_max_age_seconds` MUST equal activity-event
retention. Readiness and T106 compare the provider's secret-safe actual configuration/retention receipts to
every signed value; unavailable/mismatched limits block launch rather than accepting the manifest alone.
`runtime_delivery` MUST contain exactly `trigger-workflow` and `read-redacted-status` and can never contain
delete/export/control-plane authority. `audit_controller` cannot trigger delivery; API-delete modes require
all three signed delete capabilities on that role, while TTL-only mode carries only the signed audit/read
projection. The two role fingerprints MUST differ. The owner audit credential obtains the provider's authenticated control-plane configuration
export; runtime delivery credentials do not gain that authority. T106 verifies the actual mounted secret's
role identity equals the selected typed projection, not merely that its hash occurs somewhere. Environment fingerprint is
`SHA-256(ASCII("ever-now-novu-environment-v1") || 0x00 || RFC8785({environment_id,region}))`, where
`environment_id` is the exact case-sensitive 1..128-byte valid UTF-8 string returned by that export and
`region` is its exact case-sensitive 1..64-byte ASCII `[A-Za-z0-9_-]+` value; any actual provider value
outside those signed/readiness bounds blocks launch. Each typed access-
role fingerprint is `SHA-256(ASCII("ever-now-novu-access-role-v1") || 0x00 ||
RFC8785({role_kind,role_id,capabilities}))`; role kind is exact `runtime_delivery` or `audit_controller`,
role id is exact 1..128-byte UTF-8, and capabilities are unique canonical ASCII strings sorted bytewise.
Fixed reorder/case/extra/missing-role/capability vectors are shared by the policy signer and T106.

Every signed provider deletion class names its exact `expiry_anchor`, `maximum_age_seconds`, deletion mode,
and evidence method. Every class `deletion_mode` and `evidence_method` MUST byte-for-byte equal the policy's
top-level `provider_deletion_mode` and `provider_deletion_evidence_method`; this version deliberately selects
one provider-wide mechanism rather than permitting an unaudited per-class mixture. The class maximum MUST
byte-for-byte equal the corresponding signed provider retention field, and `due_at` is exact checked
UTC-microsecond `anchor_at + maximum_age_seconds`; overflow or an absent
anchor fails readiness. Each external object gets one append-only proof conforming to
`contracts/provider-deletion-proof.schema.json`. `object_id_sha256` is the domain-separated digest
`SHA-256(ASCII("ever-now-provider-object-v1") || 0x00 || provider_environment_sha256_raw32 || 0x00 ||
ASCII(object_class) || 0x00 || u32be(id_length) || provider_object_id_bytes)`; raw object ids never enter
general evidence. The canonical proof digest is SHA-256 over `ASCII("ever-now-provider-deletion-proof-v1") ||
0x00 || RFC8785(proof with canonical_proof_sha256 omitted and, for detached signatures, signature_b64u
omitted)`. The selected detached signer, authenticated control-plane authority, or registered provider
attestation authority MUST authenticate that digest and match the signed verifier identity, audit role,
environment, policy, object class/id digest, deletion mode/method, and timestamps.

API deletion succeeds only with authenticated `deleted` or `absent_after_authenticated_delete` after the
required class-specific delete call; TTL evidence succeeds only with `provider_expired` from the registered
attestation authority. Therefore exact `api-delete` forbids provider-expiry evidence, exact
`ttl-auto-purge` requires provider-expiry evidence, and `api-delete-plus-ttl` may select either branch but
each proof outcome/source must match the selected signed evidence method. In every branch
`effective_deletion_at <= due_at <= observed_at`; missing, late,
duplicate-conflicting, wrong-environment/class/object/policy/controller/verifier evidence fails launch and
keeps cleanup/readiness red. An aggregate provider configuration export proves configuration only; it never
substitutes for these per-object receipts.

Pre-lock validation verifies schema, canonical bytes, root/store/signatures, DB identity/chain, and a DB
`clock_timestamp()` freshness scalar: `issued_at <= db_now < expires_at`, evidence lifetime and age are
both at most 24 hours, backup `finished_at <= issued_at` and is at most 24 hours old at issue, rehearsal
`finished_at <= issued_at` and is at most 30 days old, `owner.approved_at` is within
`[issued_at, expires_at)`, `restore_rehearsal.source_backup_id` byte-equals `backup.backup_id`, and its
`source_destination_sha256` equals `backup.destination_sha256`. `retention_policy.policy_id`/digest MUST
equal the active GATE-005 policy head; the maximum age, destruction method, and destruction-evidence method
must all byte-equal its signed values. `database.name` byte-equals `current_database()` as 1..63 UTF-8 bytes,
including quoted spaces/non-ASCII names, rather than applying an invented ASCII identifier grammar. Purge deadline must be after issue but no later than
`backup.finished_at + backup_media_max_age_seconds`; a backup already too old to leave a future deadline
cannot authorize migration. The runner recomputes every exact signed inventory count and
the versioned inventory digest under the global lock; any drift refuses. After acquiring the global migration lock,
the runner re-reads the files/trust store and DB clock/identity/chain, repeats every freshness/signature/
high-water check, and in one first guard transaction create-or-exact-validates only the fixed migration
journal metadata, then atomically inserts UNIQUE evidence id plus evidence digest, approval key id/
fingerprint, trust-store generation/digest, normalized trust/policy histories, and the signed rehearsal-
copy destruction receipt. No application DDL/role/data mutation may precede this reservation.
Conflict/replay aborts. Two concurrent runners therefore elect one; a crash after reservation consumes
that evidence and requires a newly signed id, while a crash before the committed reservation mutates
nothing and may retry. Fixed valid/tamper/wrong-type/unknown-field/duplicate-key/noncanonical/time-bound/
wrong-store/revoked/overlap/downgrade/wrong-retention-policy/two-runner/crash vectors are normative.

### Artifact: credential-media destruction journal

The signed migration manifest schedules source-backup destruction; it cannot truthfully attest that future
deletion. Its strict `restore_rehearsal.copy_destruction_receipt` does attest the already-completed
rehearsal-copy deletion before issuance, binding media/destination/policy/method/time/proof digests; preflight
validates it before the lock. The first guarded journal/reservation transaction creates or exact-validates
the append-only `migration_media_destruction_receipt` metadata and imports that typed rehearsal receipt
before any application DDL/role/data mutation. The same journal records the source receipt later with evidence id, media kind
(`source-backup` or `rehearsal-copy`), lowercase SHA-256 of the media reference, destination digest,
policy id/digest, exact approved destruction/evidence methods, scheduled deadline, DB `destroyed_at`,
recorder capability, and lowercase digest of the provider/object-store's redacted proof. The unique key
is `(evidence_id, media_kind, media_ref_sha256)`; receipt bytes contain no credential, recipient, secret,
or raw provider response. The source
backup remains `destruction_pending` until a method-valid receipt proves `destroyed_at <= purge_deadline`.
For both rows, `media_ref_sha256` is exactly `SHA-256(ASCII("ever-now-migration-media-ref-v1") || 0x00 ||
u16be(kind_utf8_length) || kind_utf8 || u16be(media_id_utf8_length) || media_id_utf8)`, where kind is
`rehearsal-copy` with `media_id == restore_rehearsal.rehearsal_id` or `source-backup` with
`media_id == backup.backup_id`; lengths are 1..200 bytes. Destination, policy id/digest, and both signed
destruction-method fields byte-equal the active policy/evidence. The proof artifact's
`method_specific_redacted_receipt` is the strict discriminated object carried inside the proof schema:
signed receipt, authenticated-API status receipt, or provider-expiry receipt. Its media reference and
times byte-equal the proof. The signed branch's receipt destruction method byte-equals the top-level method;
the API branch maps `deleted` only to `verified-object-deletion`, `cryptographically-erased` only to
`cryptographic-erasure`, and `expired` only to `provider-expiration-with-proof`; provider-expiry evidence is
valid only with top-level `provider-expiration-with-proof`. The signed policy verifier identity maps exactly:
detached evidence requires `verification.public_key_sha256 == receipt.signer_identity_sha256 ==
backup_media_destruction_verifier_identity_sha256`; authenticated API requires
`verification.role_sha256 == receipt.role_sha256 == backup_media_destruction_verifier_identity_sha256`;
provider attestation requires `verification.public_key_sha256 ==
backup_media_destruction_verifier_identity_sha256`. Provider `authority_id` byte-equals the receipt and
verification, and the release-rooted signed authority registry independently binds that exact authority id
to the listed public-key fingerprint before its signature is accepted. The API branch's request/response/
status equal `verification`; the provider branch's authority and attestation digests equal `verification`.
Missing, extra, cross-branch, cross-method/status, or unequal identity fields refuse.
`canonical_redacted_receipt_sha256` is exactly `SHA-256(ASCII("ever-now-migration-destruction-receipt-v1") ||
0x00 || RFC8785(method_specific_redacted_receipt))`, and the selected verifier must authenticate that
exact embedded method-specific receipt. The proof is a maximum-8,192-byte RFC-8785-canonical artifact conforming to
`contracts/migration-destruction-proof.schema.json`; copy proof uses fixed adjacent filename
`<evidence>.destruction.<proof_id>.json`, while later source proof is canonicalized and journaled by the
same controller. The migration-evidence receipt's separate `proof_sha256` is exactly
`SHA-256(RFC8785(full_proof_artifact))`; it is never the method-receipt digest. Every duplicated media,
destination, policy, method, and time field byte-equals the receipt. Verification kind/identity byte-equals
the signed policy. `detached-ed25519` validates the listed canonical public key fingerprint and signature
over `ASCII("ever-now-migration-destruction-proof-v1") || 0x00 || RFC8785(proof without verification)`;
`provider-attestation` does the same under domain `ever-now-provider-destruction-attestation-v1` and the signed
authority; `authenticated-api` requires the exact signed audit-role fingerprint, fixed adapter request/
response digests, and a live authenticated status query inside the guard transaction before journaling.
No proof key/role supplied only by the proof can authorize itself. `destroyed_at <= observed_at <=` the
verifying DB time, with the stricter copy/source bounds below. Copy time satisfies
`rehearsal.finished_at <= destroyed_at <= evidence.issued_at`;
source time satisfies `backup.finished_at <= destroyed_at <= purge_deadline` and cannot be future relative
to the verifying DB/provider instant. Equality and +/-1-microsecond vectors, cross-kind/id/destination/policy/
method/evidence substitutions, and forged proof all fail or pass exactly at those boundaries.
Before the deadline diagnostics report due time; at/after it, a missing/late receipt raises an alert, fails
migration/maintenance readiness and subsequent release-evidence completion, and blocks another destructive
migration, but does not take the serving application down. T104 exercises due/equality/late/duplicate/
wrong-media/wrong-policy/forged-proof states; T106 proves no overdue receipt at launch handoff.

Disposable CI has no separate attestation or bypass. A harness-created isolated database exercises the
same globally locked, catalog-empty, single-use fresh-provenance path already defined above; anything
not satisfying that exact fresh path requires signed migration evidence. A caller boolean, environment
label, public DB identity, or candidate SHA never exempts the evidence gate.

## Migration and Compatibility Order

0. Before any migration/cutover against a non-synthetic environment, invoke the real runner only with a
   valid, fresh, identity/chain-bound `ever-now-migration-evidence-v1` manifest; absent/invalid/replayed
   evidence must stop before its global lock or first mutation. The manifest attests a recent restorable
   backup verified at its destination, its exact restore point/id and timestamp, and an environment-
   appropriate restore rehearsal/evidence plus named owner and rollback/forward-recovery procedure.
   Treat the pre-redaction backup as credential-bearing: encrypt at rest/in transit,
   restrict ordinary query/log/artifact access, bind the scheduled purge to GATE-005, and require the
   append-only destruction receipt by its deadline; rehearse only in a sender-disabled/no-egress isolated
   restore. Inject one synthetic
   secret canary and prove the scanner detects it without printing/uploading content; evidence contains
   only redacted metadata. Record dry-run inventory counts before mutation. Isolated disposable CI has no
   separate attestation/bypass and exercises the same globally locked catalog-empty FR-010 marker as a
   provenance-proven never-initialized official install. The fresh exemption ends when its marker is
   consumed or any user/domain/credential state
   exists. This specification authorizes no real migration or data change.
   A brand-new disposable/official install may take the fresh path only when one globally locked
   migration session recorded the marker before its first registered migration, tagged/applied the
   exact pristine chain, and the no-data/no-writer predicates above still pass; it atomically consumes
   the marker and initializes active/hpke-required. Otherwise step 3
   and step 5's full upgrade drains are mandatory.

1. Add durable account-creation proof, legacy-mode admission head/DB insert guard, policy/scope/event and guest-write-gate tables,
   constraints, cleanup indexes, credential-payload observe head/HPKE fields/enforcement plus DB
   roles/functions/views/grants, and explicit
   `legacy_unruled` account/handle metadata.
2. Backfill only `legacy_unruled` labels and inventories—no account/payment/handle ownership and no
   admission events. Historical login tokens are not evidence of prior quota consumption.
3. Deploy capability-aware code that still honors legacy admission until activation, emits only HPKE
   credential mail, refuses legacy plaintext delivery, and locks the guest gate for every compatibility
   money write. Prove every admission writer capable, lock the head into no-issuance `draining`, and
   reject both old/new issuance plus paused legacy inserts for the longest legacy/new window by DB time.
4. After `drain_until`, lock/activate the admission head and record its epoch. Exact-cap claims begin
   only now. Later mixed policy/digest writers must all be capability-aware.
5. Lock/activate `hpke_required`; inventory is now stable. Seal+replace only still-live structurally
   valid legacy credential rows under the restricted role; terminally suppress/expire/redact all
   others. Prove zero plaintext credential rows before sender/key cutover.
6. Audit legacy e-mail parser/collision, account-proof, and handle-allocation states and apply only the
   GATE-001/004/007 disposition; never rewrite/merge or infer proof.
7. Start bounded cleanup only after final GATE-005 values and a fresh recheck of the step-0 evidence.
8. Pause every guest-derived HTTP and background capability, transactionally close the guest gate and
   record its epoch, drain/classify all pre-epoch requests, jobs, timers, leases, and deferred effects,
   prove the close-versus-effect barrier for each worker, run the exposure audit against the now-stable
   state, and satisfy GATE-003 before release posture.

Steps 1–4 are additive and rollback means keep the new feature inactive while old readers remain
compatible; do not down-migrate or delete the additive schema. Step 5's plaintext sealing/redaction and
terminal suppression are intentionally irreversible in place: after it begins, rollback cannot
reconstruct erased plaintext and must restore the recorded backup to a sender-disabled/no-egress isolated
database, reconcile and secret-scan forward from the restore point, re-run the audited cutover, and purge
the media on schedule. Missing/stale/confidentiality/purge evidence or failed restore blocks rollout.

## Validation Matrix

| Invariant | Proof |
|---|---|
| Exact configured address cap | 32-way/two-pool barrier, exactly five token/mail pairs |
| Cross-scope rollback | Accept provider/source candidates then refuse address (and test each refusing scope); zero scope/token/mail writes |
| Multi-scope retry | Exhaust several scopes; response uses maximum DB-derived next-eligible instant |
| Policy/key rollout | Mixed-version/two-pool overlap cannot reset a budget; old capability fails readiness |
| Fresh-vs-upgrade provenance | Initial-schema transaction may consume one bound empty-install marker; upgrade/forged/replayed/data-bearing marker cannot bypass drain |
| DB clock | Opposing app clocks; identical admission/expiry result |
| Rolling boundary | Requests immediately before/after oldest-event expiry; exact retry instant |
| Lock order | Concurrent overlapping provider/source/address keys; no deadlock and exact counts |
| One-use verification | Two-pool consume race; one session/account effect |
| Scanner safety | Token GET/prefetch creates no account/session/consume; deliberate POST has one winner |
| Account-switch safety | Existing same/different/dead sessions cannot silently change principal |
| Session privacy | Hash only; raw value only one-time response/cookie |
| Mutation authorization | Revoke/expiry-vs-write barrier linearizes; loser makes no domain/ledger/outbox write |
| Delivery secrecy | Credential payload inaccessible to ordinary queries/logs and redacted on policy |
| Delivery crash safety | Versioned byte serializer plus digest makes crash-before-send replay exact; cross-version mismatch quarantines; crash-after-start reconciles/quarantines; definitive cached error terminates credential |
| One-command self-host | App+Postgres atomically bootstraps/reuses role-projected crypto+random DB credentials, creates least-privilege roles via one-shot setup, keeps Postgres internal, removes admin/migration from runtime, and writes one 0600 credential into validated host-only 0700 maildrop; restart/concurrency/partial/lost/default/public/symlink attacks fail |
| Migration safety | Non-synthetic rollout has verified restorable backup/restore point/rehearsal before mutation and an explicit forward/restore path after irreversible redaction |
| Cleanup safety | Million-row seed, bounded plan, idempotent rerun, live rows untouched |
| Launch cutover | Gate-close-vs-write barrier plus post-epoch exposure projection zero or fully owner-dispositioned |
| Global admission capacity | 1,000 distinct-address/source burst records lock wait, endpoint p50/p95/p99, throughput, timeouts/errors against declared budget |

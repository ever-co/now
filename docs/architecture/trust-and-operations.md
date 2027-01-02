# Trust and operations — capability scopes, staff 2FA, the moderation gate, and `now-admin.ever.co`

The design for the trust surfaces: **D82**'s capability scopes with their audit, **D97/D99**'s staff
second factor, **D85**'s strict-hold moderation gate over OpenRouter, and **D26**'s separate admin
origin. Every section names the ruling it satisfies, and every place a ruling is silent says so and
takes the conservative option (§9 collects them all in one table).

## 0. Scope of this design

**In:** the scope model and its audit; TOTP enrolment/verification/recovery and the shorter staff
session; the moderation contract, the OpenRouter gateway, the screened surfaces, the review
queue and its staff routes; the admin application, its Dockerfile, its CI matrix entry and what a
deployment's manifests need for it.

**Out, and deliberately not stubbed as done:** mail delivery and D86 buyer contact at settlement
([notifications.md](notifications.md)), and **anything that moves money**
([payments-rail.md](payments-rail.md)). `refund.issue` exists in the scope vocabulary because D26 §3
names it, and **no route consumes it**; that is the correct state, not an omission (§5.2).

## 1. What is built

The scope vocabulary and its audit, staff TOTP with recovery and the shorter staff session, the
moderation contract with the OpenRouter gateway behind it (`model-openrouter`, the workspace's only
outbound HTTP client), the screened surfaces and the review queue, account suspension
(`crates/api/src/auth.rs::refuse_suspended`), and the admin application in `apps/admin`. D76's
refund for a refused slot is ruled and **not in force** (`engine::REFUSAL_REFUND_IS_AUTOMATIC` is
`false`).

## 2. The scope model (D82)

### 2.1 The vocabulary — closed, in code and in the database

Eight scopes. The first four are **D26 §3 verbatim**; the next four are the ones rulings made since
D26 require (D82's second table).

| Scope | Gates | Ruling |
|---|---|---|
| `moderation.review` | the held-content queue and its decisions | D26 §3, D14, D85 |
| `refund.issue` | a refund outside the automatic policy path | D26 §3 — **no consumer** |
| `ledger.read` | the money record | D26 §3 |
| `account.suspend` | enforcement, including D78's threshold | D26 §3, D78 §2 |
| `appeal.rule` | ruling on an escrow refusal appeal | D76, D82 — deliberately **not** `refund.issue` |
| `evidence.review` | seeing submitted evidence: the seller's links and free text today (D109 adds evidence files from either party) | D78 §3, D87 as amended by D109, D82 |
| `payout.promote` | moving a seller's payout tier by hand | D82 |
| `scope.grant` | granting and revoking scopes | D82 §2 — **implied by no other** |

The vocabulary is closed in two places that cannot drift apart:

- `ever_now_auth::Scope` — a Rust enum with `as_str()`/`from_str()`, so an unknown scope cannot be
  *named* in code (spec 011 FR-023: unknown or deprecated scopes fail closed).
- a `CHECK` constraint on `account_scope.scope` listing the same eight, so an unknown scope cannot be
  *stored* — including by the hand-written bootstrap SQL, which is the one writer with no code path
  in front of it.

Adding a ninth scope is therefore a new migration plus an enum variant. That is deliberate: a new
capability is a deliberate act, not a string somebody typed.

### 2.2 Tables — core, not a plugin

Scopes live in **T2 core** (`crates/db/migrations`, registered in `CORE_MIGRATIONS`), not in a plugin
schema. A plugin that could grant itself a scope would make D82 §2's escalation guard decorative, and
`crates/auth` is where the workspace already declares this belongs (`Cargo.toml` members:
*"ever-now-auth — sessions, magic link, API keys, capability scopes (D12)"*).

New migration `crates/db/migrations/20260903100000_staff_scopes_and_2fa.sql`, appended to
`CORE_MIGRATIONS` in `crates/db/src/outbox.rs:18` (the guard test at `outbox.rs:517` fails if the file
is added without the registry entry).

```sql
CREATE TABLE account_scope (
    account_id  TEXT        NOT NULL REFERENCES account (id),
    scope       TEXT        NOT NULL CHECK (scope IN (
                    'moderation.review','refund.issue','ledger.read','account.suspend',
                    'appeal.rule','evidence.review','payout.promote','scope.grant')),
    granted_by  TEXT        NOT NULL REFERENCES account (id),
    granted_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
    revoked_at  TIMESTAMPTZ,
    revoked_by  TEXT        REFERENCES account (id),
    PRIMARY KEY (account_id, scope)
);
CREATE INDEX account_scope_live ON account_scope (account_id) WHERE revoked_at IS NULL;
```

**One current row per (account, scope), never a DELETE** — the no-removal rule applies to data as much
as to code, and a revoked grant that vanished would take its own history with it. Revocation sets
`revoked_at`/`revoked_by`; a re-grant is a compare-and-set that clears them and rewrites
`granted_by`/`granted_at`. The **append-only history is `staff_audit`**, below, which is where the
sequence of grants and revocations is actually recoverable from.

```sql
CREATE TABLE staff_audit (
    id          TEXT        PRIMARY KEY,                  -- ULID
    actor_id    TEXT        NOT NULL REFERENCES account (id),
    scope       TEXT        NOT NULL,                     -- the scope RELIED ON (D82 §3)
    action      TEXT        NOT NULL,                     -- e.g. 'moderation.decide'
    target_kind TEXT        NOT NULL,                     -- 'submission' | 'account' | 'appeal' | 'scope'
    target_id   TEXT        NOT NULL,
    outcome     TEXT        NOT NULL CHECK (outcome IN ('allowed','denied')),
    detail      JSONB       NOT NULL DEFAULT '{}'::jsonb,
    at          TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX staff_audit_actor  ON staff_audit (actor_id, at DESC);
CREATE INDEX staff_audit_target ON staff_audit (target_kind, target_id, at DESC);
```

`staff_audit` is **append-only in the database**, using the same trigger idiom the ledger already uses
(`crates/db/migrations/20260829160000_core_ledger.sql:58-70`): a `BEFORE UPDATE OR DELETE` trigger
that `RAISE EXCEPTION`s. An audit table a compromised staff account can edit is not an audit table.

**Denials are audited too, with `outcome='denied'`.** D82 §3 asks for the actions; a denial is the row
that matters most, and spec 011 FR-059 requires an attempt record for every authenticated denial.
`detail` carries no secret — never a token, never a TOTP code, never the raw content of a held
submission (the submission id points at it).

### 2.3 `require_scope()` — one gate, in `crates/api`

```rust
// crates/api/src/staff.rs
pub struct StaffPrincipal {
    pub account: ever_now_auth::Account,
    pub scopes: Vec<Scope>,
    pub session_created_at: OffsetDateTime,
}

/// The ONE gate. Every staff route calls it, names the scope it relies on, and gets back a
/// principal it may act as — or a refusal that has already been audited.
pub async fn require_scope(
    state: &AppState,
    headers: &HeaderMap,
    scope: Scope,
    action: &str,
    target: (&str, &str),
) -> Result<StaffPrincipal, (StatusCode, String)>;
```

It resolves in this order, and every one of the five is load-bearing:

1. **A live session** (`ever_now_auth::session_account`) — else `401`, and **no audit row**, because
   there is no actor to attribute it to (spec 011: unauthenticated probes get telemetry, not an
   actor-attributed record).
2. **The session was minted through the staff lane** (`session.staff = true`) — else `403`. A session
   created on `now.ever.co` can never become staff-grade, which is what makes D26 §4's separate-origin
   boundary structural rather than conventional.
3. **The scope is held and live** (`account_scope`, `revoked_at IS NULL`) — else `403`.
4. **The factor is enrolled** (`account_totp.enrolled_at IS NOT NULL`) — else `403` with the enrolment
   message. **This is D97's enrol-before-effect: a granted scope is inert until the factor exists.**
5. **This session has presented the factor** (`session.totp_verified_at IS NOT NULL`) **and is younger
   than the staff TTL** (`session_created_at + STAFF_SESSION_TTL > now`) — else `401` step-up.

Steps 2–5 all write a `staff_audit` row with `outcome='denied'` before returning.

Step 5's **age re-check is separate from the session's own `expires_at` on purpose**: a scope granted
*after* a long-lived session was minted must not inherit that session's 30-day life. The TTL is
enforced twice — once at mint (a staff-lane session is created with the short TTL) and once here, at
use. A gate that only checked at mint would be wrong for exactly the case that matters.

There is a **second, deliberately weaker predicate** for the enrolment routes only:

```rust
/// A session belonging to an account that HOLDS a grant — enrolled or not. The only thing it
/// admits is the 2FA enrolment lane, because `require_scope` cannot: a first grant is inert until
/// enrolment, and enrolment would be unreachable behind a gate that requires it.
pub async fn require_scope_grant(..) -> Result<StaffPrincipal, (StatusCode, String)>;
```

Without this pair the bootstrap deadlocks: the scope will not work until the factor is enrolled, and
the enrolment route cannot be reached without a working scope. Both predicates are named, both are
tested, and the difference between them is the single most bypassable thing in this design.

### 2.4 Bootstrapping — by hand, documented (D82 §4)

The first grant has no self-service writer. The runbook, which goes in the migration's own comment so
it cannot be separated from the schema:

```sql
-- Bootstrap: grant every scope to the operator's account, granted_by ITSELF (there is no prior
-- grantor, and inventing one would be a lie in the audit).
INSERT INTO account_scope (account_id, scope, granted_by)
SELECT a.id, s.scope, a.id
FROM account a
CROSS JOIN (VALUES ('moderation.review'),('refund.issue'),('ledger.read'),('account.suspend'),
                   ('appeal.rule'),('evidence.review'),('payout.promote'),('scope.grant')) AS s(scope)
WHERE a.email = '<operator address>'
ON CONFLICT (account_id, scope) DO NOTHING;
```

The grant is inert until the operator enrols a factor at `now-admin.ever.co/2fa`. **That is the intended
sequence** and it is what makes "the first grant creates an unprotected privileged account" (D97 §1)
impossible here.

## 3. Staff 2FA (D97, D99)

### 3.1 The tension D97 states, and what it forces

D12's rationale is *"no passwords anywhere: nothing to leak, nothing to reset"*, implemented literally
— every secret column in `crates/auth` is a SHA-256 of a 256-bit random value. **A TOTP seed cannot be
hashed**, because verification needs the plaintext. D97 §1 therefore requires three things this design
supplies: encryption at rest with an out-of-database key, hashed recovery codes, and
enrol-before-effect.

### 3.2 Tables

```sql
CREATE TABLE account_totp (
    account_id     TEXT        PRIMARY KEY REFERENCES account (id),
    secret_cipher  BYTEA       NOT NULL,        -- XChaCha20-Poly1305 over the 20-byte seed
    secret_nonce   BYTEA       NOT NULL,        -- 24 bytes, fresh per write
    key_id         TEXT        NOT NULL,        -- which key encrypted it; makes rotation possible
    enrolled_at    TIMESTAMPTZ,                 -- NULL until the codes are acknowledged (D99)
    last_used_step BIGINT,                      -- replay defence: one acceptance per time step
    pending_cipher BYTEA,                       -- a replacement waiting for its first code: seed,
    pending_nonce  BYTEA,                       --   nonce, key and recovery-code set. All four are
    pending_key_id TEXT,                        --   set or none is
    pending_set_id TEXT,
    created_at     TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE TABLE account_recovery_code (
    account_id TEXT        NOT NULL REFERENCES account (id),
    code_hash  TEXT        NOT NULL,            -- SHA-256, like every other secret here
    used_at    TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (account_id, code_hash)
);

ALTER TABLE session
    ADD COLUMN staff            BOOLEAN     NOT NULL DEFAULT FALSE,
    ADD COLUMN totp_verified_at TIMESTAMPTZ;

ALTER TABLE account
    ADD COLUMN suspended_at     TIMESTAMPTZ,
    ADD COLUMN suspended_reason TEXT,
    ADD COLUMN suspended_by     TEXT REFERENCES account (id);
```

All of it in the one new core migration. **The applied `20260830230000_core_identity.sql` is not
edited** — `crates/db/migrations/README.md` documents exactly the checksum failure that would cause.

### 3.3 The seed's encryption (D97 §1.1)

- **Cipher:** XChaCha20-Poly1305 (`chacha20poly1305`, MIT/Apache-2.0; `chacha20` is already in
  `Cargo.lock`). A 24-byte random nonce per write means no nonce-reuse discipline to get wrong.
- **AAD = the account id.** A ciphertext lifted from one row and pasted into another fails to decrypt,
  so a database-write attacker cannot move a factor they control onto an account they do not.
- **Key:** `EVER_NOW_TOTP_KEY` — 32 bytes, base64, read **once at boot**. In a deployment it arrives
  through a Kubernetes Secret from the deployment's secret store; on a laptop it is a `.env` value. It is
  never in the database, which is the whole point.
- **Absence is a closed door, not a warning.** If `EVER_NOW_TOTP_KEY` is missing or malformed, the
  **entire `/v1/staff` router is not mounted** and every staff path answers `404` — the same
  reachability-tied posture `EVER_NOW_DEV_MAIL` already takes (`crates/api/src/lib.rs:167-186`). A
  deployment that cannot verify a second factor must not serve a surface that depends on one.
- **Rotation:** `key_id` names the key that encrypted each row. Re-encrypting under a new key is a
  read-decrypt-write over a handful of rows; no design work is deferred to make it possible.

### 3.4 TOTP itself

RFC 6238, HMAC-SHA-1, 6 digits, 30-second step, **±1 step skew** (three steps accepted: previous,
current, next). `hmac` and `sha1` are already in `Cargo.lock`. Base32 for the provisioning URI is
**hand-written in `crates/auth/src/totp.rs`** against RFC 4648 §10's fixed vectors rather than adding a
dependency for thirty lines — the same call `crates/auth/src/lib.rs:100-108` already makes for hex.

**Replay:** `last_used_step` records the step a code was accepted at; a code for that step or any
earlier one is refused. Without it the skew window is a 90-second replay window for anyone who watches
the person type.

### 3.5 Enrolment — two steps, because D99 requires acknowledgement

```
POST /v1/staff/2fa/enrol            (require_scope_grant)
  -> mints a seed, encrypts it, writes account_totp with enrolled_at = NULL
  -> mints 10 recovery codes, stores SHA-256 of each
  -> returns the otpauth:// URI + the 10 RAW codes.  THIS IS THE ONLY TIME THEY EXIST.

POST /v1/staff/2fa/enrol/confirm    (require_scope_grant)
  body { code: "123456", codes_acknowledged: true }
  -> verifies a live TOTP code AND the acknowledgement
  -> sets enrolled_at.  Only now does any granted scope become effective.
```

D99: *"Enrolment must not complete until the codes have been shown and acknowledged"* and *"a code the
server can display twice is not a recovery code"*. Both are structural here: the raw codes exist in
exactly one HTTP response, and `enrolled_at` — the flag `require_scope` reads — is written only by the
confirm step.

**Over a live factor the new one waits.** A re-enrolment (by a session that presented the live factor) stores
the new seed and its code set in the `pending_*` columns. The live factor, its recovery codes and the sessions
that presented it stay in force; confirming the new one swaps it in, ends the old codes and de-authenticates
every session, in one transaction. One nobody confirms costs nothing, and a recovery drops it.

**Where the codes go is off-system (D99 §1):** the staff member's password manager and paper. Ever Now stores only
hashes; nothing here writes them to a secret store, to a log, or to the admin app's storage. The admin page
says so in as many words, because a recovery path that shares a failure mode with the thing it
recovers is not a recovery path.

### 3.6 Verification, session TTL and recovery

```
POST /v1/staff/2fa/verify   { code }  -> sets session.totp_verified_at
POST /v1/staff/2fa/recover  { code }  -> consumes ONE recovery code (single-use), sets
                                         totp_verified_at, and CLEARS enrolled_at so the next
                                         action must re-enrol a fresh seed.
```

A recovery also **retires the seed** (spec 047 FR-010, whose route for workspace owners runs the same
function, `ever_now_auth::staff::recover_factor`). Clearing `enrolled_at` alone would leave the old seed on the
row, and the confirm step accepts any live code for the stored seed: whoever held the lost device and a session
could turn the lost factor back on. The row's replay step is set past every step there is, so no
code of that seed is accepted until a new enrolment writes a new seed and resets it. With it, in the same
transaction: every OTHER session of the account is revoked, and the account's address is mailed. A recovery on
an account with no factor enrolled is refused (`409`) and spends no code.

Recovery deliberately does not restore the old factor — the factor is presumed lost, and leaving it
live would leave a credential nobody controls. Re-enrolment issues a new seed and a new set of ten
codes, invalidating the old ones.

**`STAFF_SESSION_TTL = 12 hours`,** against `SESSION_TTL = 30 days` for everyone else
(`crates/auth/src/lib.rs:69`). D97 §1 requires "a shorter session TTL" and rules no number; §9 records
this as a chosen value. Twelve hours covers a working day with overrun, and stops a forgotten browser
from carrying ledger-read authority overnight. It is **absolute, not sliding** — there is no renewal on
activity, so the ceiling is a ceiling.

### 3.7 The lockout, stated because D97 §1.3 insists on it

The budget is five wrong codes, then fifteen minutes. It is counted in the same transaction the
route commits — see §6A.1 for why that sentence is load-bearing.

If one person holds every scope and loses both copies of the recovery codes, the staff desk is
unreachable: no moderation queue, no appeals, no scope grants, and nobody else who can restore it. The
only remaining path is editing `account_totp` in the database. An operator avoids this by granting
scopes to a second person.

## 4. The moderation gate (D85)

### 4.1 Crate layout, and the tier rule it must not break

```
crates/contracts/model-gateway   (T1)  ModelGateway trait, ChatRequest/ChatResponse, GatewayError
crates/contracts/moderation      (T1)  ModerationScreen trait, Verdict, Category, FailureClass,
                                       and the fail-closed guard (§4.4)
crates/plugins/model-openrouter  (T4)  OpenRouter over the gateway contract; HttpOutbound
crates/plugins/moderation-ai     (T4)  the screen, over a ModelGateway — never over OpenRouter
crates/plugins/moderation-policy (T4)  the policy text + category map + the embargo list (§4.7)
```

🛑 **`moderation-ai` must not depend on `model-openrouter`.** T4 plugins have no sibling edges —
`tools/check-crate-tiers.mjs` enforces it and `tools/preflight.sh` runs both it and its self-test. The
wiring is the composition root's job, using the pattern `payments-stripe` already established
(`crates/plugins/payments-stripe/src/lib.rs:80` exposes `rail()` for the root to hand on):

⚖️ **The same rule applies to `moderation-policy`.** The prompt
prefix lives there, `moderation-ai` sends it, and both are T4 — so the policy arrives through a
`PolicySource` trait in the T1 contract, injected by the root exactly like the gateway. As built:

```rust
// crates/api/src/plugins.rs — build()
let gateway = OpenRouterGateway::from_env()?.map(Arc::new);
host.add(Arc::new(OpenRouterPlugin::with_gateway(gateway.clone())))?;

let policy = Arc::new(EverNowPolicy::from_env()?);   // a malformed embargo list STOPS THE BOOT
host.add(Arc::new(ModerationPolicyPlugin::new((*policy).clone())))?;

let moderation = Arc::new(ModerationPlugin::with_gateway_and_policy(
    gateway.map(|g| g as Arc<dyn ModelGateway>),
    Some(Arc::clone(&policy) as Arc<dyn PolicySource>),
));
host.add(Arc::clone(&moderation) as Arc<dyn Plugin>)?;
let screen = moderation.screen();                 // None when EITHER is absent
```

The gateway is built by the root rather than by the plugin's `init`, because the screen needs it
*before* `host.start()` runs. `with_gateway_and_policy(None, _)` and `(_, None)` are both legitimate
builds — and they screen nothing, so **every submission holds**. That is the correct behaviour for a
deployment with no gateway configured, and it is the same fail-closed rule as an outage (§4.4).

🛑 **The one door out of that, and its leash.** A local stack and the e2e suite boot on loopback with
no `OPENROUTER_API_KEY`, where holding everything would make the whole suite assert the fail-closed
path and nothing else. `EVER_NOW_MODERATION_ALLOW_ALL=1` installs `fake::FixedScreen::pass()` — and
`check_moderation_door_binding` **refuses to bind anywhere but loopback** with it set, the same
reachability-tied posture, and the same refusal, as `EVER_NOW_DEV_MAIL`. Its only valid value is `1`; any
other explicit value is a boot failure rather than a quiet guess.

### 4.2 The screened surfaces (AUP §8.1, D85)

`Surface` in `crates/contracts/moderation/src/lib.rs` is the list, and it is deliberately not
`#[non_exhaustive]`: the API routes a staff approval by matching on it, so a new surface breaks the
build there instead of falling into an arm that publishes nothing.

| Surface | Where it is submitted | What "hold" means there |
|---|---|---|
| profile display name, bio, tagline, intake line | `PUT /v1/my/profile` -> `crates/api/src/profiles.rs`; one surface each, so a held field never supersedes another | stored, not rendered publicly; the previous value keeps showing |
| an agent's model line, skills, experience summary, track record (spec 031) | same | same |
| handle at claim | `POST /v1/handles/claim` -> `crates/api/src/auth.rs` | the handle is **not** claimed; the name stays available |
| tag name at mint | `POST /v1/tags/{slug}/claims` -> `crates/api/src/claims.rs` | **the claim is refused and no money moves** — see §4.6 |
| external link destination | `PUT /v1/my/profile` (the D45 typed-link list) | the link row is stored and omitted from the public card |
| external link **label** | same request, its own submission (`subject_kind = "link.label"`) | the link stays live; the previous label keeps showing — see §6A.5 |
| team member (spec 030) | the team's member list, one subject per member | that member is held; the rest of the team shows |
| feedback comment (D5) | `POST /v1/slots/{id}/feedback` -> `crates/api/src/feedback.rs`; the rating is not screened | the whole submission is refused (`409`) so the reviewer can rewrite it while the window is open |

The public profile read separates `published` from `held`, so the hold is real on every profile
surface.

D85 §5: **seller evidence (D78/D87) is NOT screened** and must not be added to this path without a new
ruling. The evidence lane is `evidence.review`'s, and the screen never sees it. A test asserts the
absence, with a control (§8.3).

**Planned evidence uploads (D109).** The draft for Feature 027 would let buyers and sellers
submit evidence files. The following requirements keep them out of the screening path.

- **Seller evidence files** are D78's seller evidence, so D85 §5 covers them as it stands.
- **Buyer evidence files** are not named in D85. D109 treats them the same way as an engineering
  default, for D85 §5's own reason: evidence can carry call recordings and third-party personal data.
- **Virus scanning is not moderation.** A scan (D109 §7) looks for malware in a file. It judges
  nothing against the AUP, holds nothing for staff, and is not a screened surface.
- **The screened list is text and link surfaces** (D85 (b).1), not images.

Spec 027 (`specs/027-uploads-media-storage/`, FR-011, a draft awaiting approval) carries the
same rule.

### 4.3 The pipeline

```
submit ──▶ canonicalise (existing: slug / handle rules)
        │
        ├──▶ [outside any transaction]  screen_or_hold(gateway, request)
        │       policy prefix (byte-identical, cached) + the submitted content
        │       fixed model openai/gpt-5.6-luna, data collection denied, 6 s timeout
        │       no credit left (402): the fixed free model z-ai/glm-5.3:free, in the same 6 s
        │       ▼
        │    Verdict ∈ { Pass, Fail{cats}, Unsure{cats}, Unavailable{class} }
        │
        └──▶ [one transaction]
               INSERT p_moderation.submission (state = published | held)
               INSERT p_moderation.screen     (the verdict, verbatim, with its versions)
               if !verdict.publishes():
                   INSERT p_moderation.review (priority, due_at)
                   Effect::Event moderation.held            -> outbox topic "moderation"
                   if Unavailable:
                       Effect::Event moderation.screen_unavailable
                       tracing::warn!(target: "ever_now.moderation", …)
               else:
                   the domain write proceeds (profile row, handle claim, link, tag mint)
             COMMIT
```

**The model call is outside the transaction, always.** A network call inside a domain transaction holds
row locks across an unbounded wait — the invariant spec 019 §9.1 states for notifications, and the same
reason applies here. The screen is synchronous and pre-publication because D85 §4 rules it
latency-sensitive (standard rate, not batch; batch is for re-screening existing content, which is a
different job and not built).

### 4.4 The fail-closed guard, named

```rust
// crates/contracts/moderation/src/lib.rs
#[non_exhaustive]
pub enum Verdict {
    Pass,
    Fail        { categories: Vec<Category> },
    Unsure      { categories: Vec<Category> },
    Unavailable { class: FailureClass },   // timeout | transport | http_5xx | http_4xx
                                           // | parse | unconfigured | rate_limited
}

impl Verdict {
    /// 🔒 THE FAIL-CLOSED GUARD (D85 §a and §3). The only verdict that publishes is `Pass`.
    ///
    /// Fail, unsure and every screening FAILURE hold. D85 §3 calls the failure state "a FOURTH
    /// state" and says strict hold makes it load-bearing: an OpenRouter outage stops publication,
    /// and that is the chosen behaviour, not an accident.
    #[must_use]
    pub const fn publishes(&self) -> bool { matches!(self, Self::Pass) }
}

/// Screens, and converts EVERY error into a held verdict. Deliberately returns `Verdict` and not
/// `Result<Verdict, _>`: with a `Result`, one `?` in one caller would carry a screening failure
/// past the decision point into an error handler that might answer 500 and leave the caller free
/// to retry into a publish. There is no error to propagate here — there is only a verdict.
pub async fn screen_or_hold(screen: &dyn ModerationScreen, request: &ScreenRequest) -> Verdict;
```

Two properties are worth the words:

1. `publishes()` is the **single** predicate. No call site writes `matches!(v, Verdict::Fail(_))` or any
   other spelling; the guard is one function so the control test in §8.3 can prove the whole system
   fails when it is weakened.
2. `screen_or_hold` is infallible **by type**. This is the design decision that makes the outage case
   unforgettable rather than a thing a future caller must remember.

### 4.5 The alert (D85 §3)

*"A silent hold-everything is indistinguishable from a quiet day."* Three channels, because the first
two are for machines and the third is for the one person who will actually notice:

- `tracing::warn!(target: "ever_now.moderation", verdict = "unavailable", class = …, surface = …)` — a
  stable target an alert rule can match.
- `moderation.screen_unavailable` on the outbox topic `moderation` — a committed fact, so an alerting
  consumer sees exactly the failures that really held content.
- The admin desk renders **"the screen last answered at T"** beside the queue, so an empty queue and a
  dead screen never look the same (§6.2, page 4).

`moderation.held` is emitted for *every* hold, carrying `{submission_id, surface, verdict, categories,
priority}` and **never the content itself** — an outbox row fans out to the realtime hub, and held
content is by definition content nobody has cleared for publication.

### 4.5.1 After the outage: the screen is asked again

A hold made because the screen could not answer was never judged, so it does not wait for a person by
default. Each API process that has a database and a real screen runs `crates/api/src/recheck.rs`: it takes
the oldest such hold, asks the screen outside any transaction, and acts on the answer in one.

| The answer | What happens |
|---|---|
| `pass` | the same bytes are published through the same features an approval uses, and the review closes with `decided_by = automatic-screen`. A handle is not claimed for anybody: its owner claims it again and is not screened twice |
| `fail`, `unsure` | it stays held for a person, now under that verdict, its categories and that tier's deadline (never a later one than it had), and `moderation.held` is emitted |
| still no answer | nothing is written and nobody is alerted twice. The next question waits 2 minutes, then twice as long each time, up to 30 minutes |

It never asks about bytes a model has judged, in this submission or an earlier one
(`store::next_unjudged`), and it goes round the queue, so one text the screen cannot read does not stand in
front of the others. Text replaced or decided while the question was open is left alone. It asks about one
text at a time at the normal rate (D85 §4), and a person can still decide any of these holds first.

The development door (`EVER_NOW_MODERATION_ALLOW_ALL`) does not start it: that would publish what an earlier
run held.

### 4.6 The one place a hold cannot mean "hold" — the tag mint

`POST /v1/tags/{slug}/claims` (`crates/api/src/claims.rs:84`) **mints the tag by paying for it**: the
first claim that clears the minimum brings the board into existence. "Hold the content" has no meaning
for an object that a payment creates.

D85 is silent on this. **The conservative option, taken here:** the tag name is screened *before* the
claim transaction opens; a non-`Pass` verdict **refuses the claim with `409` and no money moves**, and
writes a `p_moderation.review` row for the name so a staff approval can clear a false positive and let
the claimant retry. The alternative — taking the money and holding the board — would strand a paid claim
on a board nobody can see, and no ruling authorises that. Asserted by a test on the `ledger_entry`
count, with a control (§8.3).

### 4.7 Policy, categories, and the embargo list as configuration

`moderation-policy` owns three things, all versioned together under one `policy_version` digest that is
stored on every `p_moderation.screen` row:

1. **The prompt prefix** — the AUP's own §3.1–§3.10 categories, rendered as the classification
   instruction. It is **byte-identical on every call and sent first**, which is what makes it a cached
   prefix (D85 §b's economics depend on this; the cache read is $0.02/MTok against $0.20 uncached).
2. **The category map** — `Category` variants named for AUP sections, so a verdict is traceable to
   published policy rather than to a model's free text.
3. **The embargo list, as configuration** — `EVER_NOW_EMBARGOED_REGIONS`, defaulting to AUP §3.9's list:
   `CU, IR, KP, SY, UA-43, UA-14, UA-09` (Cuba, Iran, North Korea, Syria, Crimea, Donetsk, Luhansk).
   **Configuration, not a constant**, because §3.9 commits to *"following the law as it changes"* and a
   sanctions list that needs a release to change is a compliance defect. It is interpolated into the
   policy prefix (so a submission offering services into an embargoed jurisdiction is a `fail`).

   The list shapes what the screen is told; it does not filter visitors. A deployment that must
   refuse requests from a region does so at its own edge.

### 4.8 The tiered SLA (D85 §c)

`priority = 0` for the manifestly-illegal categories — AUP §3.1 (sexual services), §3.2 (illegal
services), §3.8 (minors), §3.9 (sanctions) — with `due_at = created_at + 24h`. Everything else is
`priority = 1` with `due_at = created_at + 7 days`, which the admin shows as "as soon as we can" rather
than as a published number, because D85 §c deliberately softened everything outside the four.

### 4.9 The OpenRouter call, and the retention posture D85 §2 requires to be *verified*

| Property | Value | Why |
|---|---|---|
| Endpoint | `POST https://openrouter.ai/api/v1/chat/completions` | |
| Model | `openai/gpt-5.6-luna`, pinned, **no picker** | D85 §b |
| Model without credit | `z-ai/glm-5.3:free`, pinned. Asked once, only after the first model is refused with a 402, with the same policy, schema and retention filters, in what is left of the 6 s. The screen row names the model that decided, and every such screen logs `reason = "out_of_credit"` under `ever_now.moderation`. Free calls are limited to 20 a minute and, for the whole account, 1,000 a day; past that, or with a negative balance, the call is refused and the content holds | D131 |
| Auth | `Authorization: Bearer $OPENROUTER_API_KEY` | read from the environment — never echoed, never committed |
| Attribution | `HTTP-Referer`, `X-Title` from the environment | OpenRouter's documented attribution headers |
| Retention | `provider.data_collection = "deny"` + `provider.zdr = true`. **`require_parameters` is NOT sent** — see the live check below | D85 §2 |
| Timeout | 6 s connect+read; a timeout is `Unavailable{Timeout}` and therefore a hold. The screen sends its `SCREEN_TIMEOUT` (6 s) as `ChatRequest::timeout` and the gateway honours the deadline each request carries, capped at `MAX_REQUEST_TIMEOUT` (120 s, a backstop for the assistant's longer calls) and never spending more than 6 s connecting | D85 §3 |
| Log target | every gateway event about a screening call is logged under `ever_now.moderation`. The request's `Purpose::Moderation` selects it through a `match` whose arms each carry a constant target, because a `tracing` target is static; assistant calls log under `ever_now.assistant` and never reach the alert. Tests in both plugins capture the events and assert the literal: `crates/plugins/model-openrouter/tests/log_targets.rs` and `crates/plugins/moderation-ai/tests/alert_log_target.rs`. Each is the only test in its binary, because a thread-scoped capture that shares a process with tests reaching the same callsite loses events to a tracing-core interest race (86 failures in 150 runs as a unit test) | D85 §3 — a moved target disarms the alert silently |
| Post-deploy smoke | after every model-gateway change reaches an environment, run `kubectl exec -n <namespace> deploy/ever-now-api -- ever-now-admin moderation-smoke` in the pod that serves the merged image. It screens a plainly clean bio with the deployment's own composed screen (one real call on its key) and requires `pass`, then sends the same screen with a key that is not a credential and requires `Unavailable`, an upstream answer, and the screen's alert line plus the gateway's line each logged once under the literal `ever_now.moderation`. Exit 1 names every reason. While the account has no credit the first half stays `NOT PROVEN` even when the free model passes the bio, because that screen logs the `out_of_credit` alert: top the account up, then run it again. It captures its own events, so it proves this build's targets, not a log pipeline or an alert rule; it writes nothing and never runs in CI. Tested against a fake in `crates/cli/tests/moderation_smoke.rs`, with the moved-target cases in `crates/cli/src/moderation_smoke.rs` | spec 021 FR124 |
| Plugins | **no `plugins` key is ever sent**, for either purpose: zero retention covers routing to endpoints, not OpenRouter's plugins | D85 §2, D107 |
| Retries | **none inside the request path.** One screening call, then a verdict; an account without credit is the one case with a second call, to the other model | a retry loop on a latency-sensitive pre-publication path turns one slow provider into a slow site; the hold is already the safe answer |
| Client | `reqwest` with `rustls-tls`, `default-features = false` | `openssl` is banned by `deny.toml`; every transitive crate (`hyper`, `hyper-rustls`, `rustls`, `http`, `url`, `base64`) is already in `Cargo.lock` |

⚖️ **The live check — and this is the row D85 §2 exists to protect.** The live check is
`crates/api/tests/live_openrouter.rs` (an `#[ignore]`d test, so it is a command anyone can re-run
rather than a sentence somebody wrote). It holds two facts, both invisible to any test that only
inspects the request body:

1. **`require_parameters` is never sent.** It filters on *sampling and format parameter support*,
   not on retention, and with it set the live API answers `404 No endpoints found that can handle
   the requested parameters` (`failed_routing_step: "Filter by Parameters"`) — which would hold
   **100% of submissions**: fail-closed, and useless. `data_collection` and `zdr` are **already
   hard filters** and need no third field; without `require_parameters` the call routes to a
   zero-retention endpoint.
2. **`MAX_OUTPUT_TOKENS` is 2048, not the verdict's size.** The verdict is 34 bytes, but this model
   *reasons*, and reasoning tokens count against the same ceiling before any answer is emitted. A
   truncated generation returns EMPTY content: unreadable, therefore a hold, on a plainly clean bio.
   At 256 that happened about once in fourteen calls. The headroom costs nothing (output is billed
   per token generated).

**Latency.** Screening calls take about 1 to 4 seconds against the 6 s deadline. A call that misses
the deadline holds clean content.

**D85 §1's sub-processor disclosure.** The ruling is not optional: *"OpenRouter **and** the
upstream provider are sub-processors of user-submitted content … Both must be named in the Privacy
Policy and in the central sub-processor registry."* The served page,
`apps/web/src/routes/privacy.tsx`, names OpenRouter and the provider behind each model in §4: a screening gate makes *"nothing else is shared
with any third party"* false the moment `OPENROUTER_API_KEY` is set in an environment carrying real
user content.

## 5. The staff API (D26)

### 5.1 Shape

A **separate router**, `staff_router()` in `crates/api/src/staff.rs`, nested at `/v1/staff` and mounted
only when `EVER_NOW_TOTP_KEY` parses (§3.3). D26 §2: *"a public route that 'just happens' to return more for
staff is the pattern that leaks."* Nothing under `/v1/staff` is reachable with an ordinary session, and
nothing outside it consults a scope.

The admin browser never calls the API directly: `apps/admin/serve.mjs` proxies, exactly as
`apps/web/serve.mjs` does, forwarding the cookie as `x-ever-now-session`. So there is **no CORS surface at
all** — a stronger version of D26 §4's separate-origin boundary than a CORS allowlist would be.

### 5.2 Routes

| Method | Path | Scope | Notes |
|---|---|---|---|
| POST | `/v1/staff/auth/login` | — | magic link; the mail lands on the **admin** origin (`EVER_NOW_ADMIN_URL`) |
| POST | `/v1/staff/auth/verify` | — | mints a session with `staff = true` and the 12 h TTL; **not yet staff-grade** |
| POST | `/v1/staff/2fa/enrol` | grant-present | URI + 10 codes, once |
| POST | `/v1/staff/2fa/enrol/confirm` | grant-present | sets `enrolled_at` |
| POST | `/v1/staff/2fa/verify` | grant-present | sets `totp_verified_at` |
| POST | `/v1/staff/2fa/recover` | grant-present | consumes a code, forces re-enrolment |
| GET | `/v1/staff/me` | any live scope | scopes held, 2FA state, session expiry |
| GET | `/v1/staff/moderation` | `moderation.review` | the held queue, ordered priority, due, id |
| GET | `/v1/staff/moderation/{id}` | `moderation.review` | the content, the verdict, the rationale |
| POST | `/v1/staff/moderation/{id}` | `moderation.review` | `{decision: approve\|reject, reason}` |
| GET | `/v1/staff/appeals` | `appeal.rule` | list; evidence **omitted** |
| GET | `/v1/staff/appeals/{id}` | `appeal.rule` | evidence links present only with `evidence.review` |
| POST | `/v1/staff/appeals/{id}` | `appeal.rule` | `{outcome: upheld\|declined, reason}` — **moves no money** |
| GET | `/v1/staff/ledger/entries` | `ledger.read` | read-only over the published read views |
| GET | `/v1/staff/accounts/{id}` | `account.suspend` | the account, its refusal rate (D78 §2) |
| POST | `/v1/staff/accounts/{id}/suspend` | `account.suspend` | `{suspended: bool, reason}` |
| POST | `/v1/staff/accounts/{id}/payout-tier` | `payout.promote` | writes through `ever_now_plugin_wallet::store::set_tier` |
| GET | `/v1/staff/scopes` | `scope.grant` | who holds what, and whether their factor is enrolled |
| POST | `/v1/staff/scopes` | `scope.grant` | `{account_id, scope, granted: bool}` |

Every row writes exactly one `staff_audit` entry naming the scope in its own column — allowed or denied.
`POST /v1/staff/scopes` writes one under `scope.grant`, which is the audit D82 §3 most needs: *"the log
is the entire point"* for the capability that creates capabilities.

**`refund.issue` has no route here.** It is grantable, auditable and unused, because every refund path
belongs to the money path ([ledger-and-money-path.md](ledger-and-money-path.md)). A fake route would
be worse than none.

**`payout.promote` writes through the wallet plugin's own store**, never with raw SQL into
`p_wallet.seller` — plugin isolation (D70). The current ladder is `CHECK (tier BETWEEN 0 AND 2)` (D3); if
D91/D92 widen it, the constraint moves in a wallet migration and this route inherits it rather than
working around it.

### 5.3 Field projection — holding one scope does not reveal another's data

`GET /v1/staff/appeals/{id}` returns the appeal for `appeal.rule`, and the **evidence URLs and free text
only when the same session also holds `evidence.review`** (spec 019 FR-034). D82 says in as many words
why: evidence is a different data class, and conflating the two would give every appeal reviewer access
to material the ruling deliberately separated.

Evidence is rendered as **unverified assertion** — D87: *"Nothing may present link evidence as
verified."* The API returns `{url_as_submitted, submitted_at, verified: false}` and the record stores
the URL exactly as given plus the timestamp (D87's "record the submission, not just the link"), because
a link is not immutable and what staff review may not be what the seller submitted.

D109 allows a future evidence upload alongside a link. A file would preserve the submitted
content even if the link changes. **An uploaded file would still be unverified evidence**
(D109 constraint 8): the claim in it is still the submitter's, and D78's weighing, D82's
separate `evidence.review` scope and D76's rule that an appeal moves no money all apply unchanged. The
projection above has no file fields.

### 5.4 Suspension actually suspends (D78 §2)

A suspend button that writes a column nobody reads is a lie in the UI. `account.suspended_at` non-null
causes a `403` on the **money and action lanes only** — the places that already check
`state.require_auth`: `crates/api/src/claims.rs:92` and the bid/listing/pause/floor lanes in
`crates/api/src/market.rs`. Reads, the dashboard and sign-in are untouched, because D78 says
*"suspension stops the buyer buying"* and nothing wider was ruled.

### 5.5 Appeals — the table exists, the source does not yet

`p_moderation.appeal` records the appeal by value (slot id, seller handle, buyer account id — no
cross-schema FK, the same isolation `p_profiles` keeps for handles), the seller's free text, the
submitted links, and the ruling.

**Nothing creates appeals today.** D76 is ruled and *not in force* — its own status section says so, and
the escrow branch is held, not shipped. The seller-facing filing surface belongs to escrow; this page
owns the table, the staff read and the ruling. **The queue is therefore correct and empty**,
and the admin's empty state says exactly why (§6.2, page 7) rather than implying a working feature. That
is constitution X, not a caveat.

D76 §3 and D97 §2 are enforced structurally: the appeal handler returns `Effects::none()` and has **no
access to a `MoneyCommand`**. An upheld appeal changes the record and the buyer's refusal standing; it
does not reverse the refund, does not pay the seller, does not re-charge the buyer. D97 §2's consequence
— that the seller-side refusal rate counts **net of upheld appeals** — is recorded as a field on the
ruling so D96 §4's demotion arithmetic can honour it when it is built.

## 6. The admin application (D26)

### 6.1 Shape

`apps/admin` becomes a real SolidStart 2 app on the `apps/web` conventions: `serve.mjs` proxying `/v1`
to `EVER_NOW_API_URL`, `@solidjs/start` file routes, forms that are real POSTs.

Differences from `apps/web`, each with a reason:

- **It ships a client runtime.** `apps/web` keeps public routes runtime-free for the crawler and the
  cold visitor; the admin has neither. Every page is authenticated, so the runtime costs nothing that
  matters. **Every mutation is still a real `<form>` action**, so the queue is usable if the bundle
  fails — the discipline survives even though its original reason does not.
- **`noindex` everywhere**: `X-Robots-Tag: noindex, nofollow` from `serve.mjs` on every response, plus a
  `robots.txt` disallowing all. A separate origin is not a secret origin.
- **Framing denied** with the same two headers `crates/api/src/lib.rs:195-206` applies.
- **Its own cookie name**, `ever_now_admin_session`. The origins are already separate, so this is
  belt-and-braces — but it also means a copied cookie jar cannot confuse the two sessions.
- `apps/admin/src/index.ts`'s comment — *"Same domain, behind staff auth"* — **is replaced**, since D26
  explicitly withdrew that design and D82 §4 flags it as a trap for the next builder.

### 6.2 Information architecture

| # | Route | Scope | States, including the empty ones |
|---|---|---|---|
| 1 | `/login` | — | idle · sent ("check your mail; the link works once, for 15 minutes") · `429` rate-limited · API unreachable (says so; never renders as a typo) |
| 2 | `/login/verify` | — | consumes the token, sets the cookie, -> `/2fa` |
| 3 | `/2fa` | grant-present | **enrol** (QR + the 10 codes + a "written down" checkbox — shown once, Ever Now keeps only hashes) · **confirm** · **verify** (6-digit box) · **recover** (code entry, warns that recovery rotates the factor) |
| 4 | `/` — the desk | any | per-queue counts, the scopes this session holds, session expiry, and **"the screen last answered at T"** with a red banner when the last verdict was `Unavailable`. With zero effective scopes: "Your account holds no live capability" — and if grants exist but the factor does not, it says *that* instead, with a link to `/2fa` |
| 5 | `/moderation` | `moderation.review` | rows: surface · subject · verdict · categories · age · due (priority 0 flagged, 24 h). **Empty:** "Nothing held. The screen is passing everything it sees — last answer T." An empty queue and a dead screen must never look alike |
| 6 | `/moderation/{id}` | `moderation.review` | the content verbatim, the model's verdict + categories + rationale, and **Approve** / **Reject (reason required)**. Reject keeps the content held and records the reason |
| 7 | `/appeals` | `appeal.rule` | **Empty:** "No appeals. The escrow refusal path (D76) is not yet in force, so none can exist yet." Not "no results" |
| 8 | `/appeals/{id}` | `appeal.rule` (+ `evidence.review` for the evidence block) | standing banner: **"No appeal outcome moves money (D76, D97 §2)."** Evidence links labelled "submitted by the seller — unverified", `rel="nofollow noreferrer"`, with the submission timestamp beside each. Without `evidence.review` the block reads "this account does not hold evidence.review" |
| 9 | `/ledger` | `ledger.read` | entries and postings, filterable by date and reference; read-only, with no control that could write |
| 10 | `/accounts/{id}` | `account.suspend` | the account, its D78 refusal rate, suspend/unsuspend with a required reason. The payout-tier control renders only with `payout.promote` |
| 11 | `/scopes` | `scope.grant` | who holds what, **and each holder's 2FA state**, because a granted-but-inert scope is otherwise a mystery ("I granted it and nothing happened"). Grant/revoke with a confirmation naming the account and the scope |

**Navigation renders only what the session's scopes admit.** A direct URL to an unadmitted page returns
a `403` page that **names the missing scope** — staff are a tiny known set, so naming it is help rather
than disclosure.

### 6.3 Five constraints only the built app shows

Each of these shows only when driving the built container or the real browser; **no unit test
catches any of them**. Each is stated with the failure it prevents, because the shape is more useful
than the fix.

**1. The session has FOUR states, not two.** §6.2's table assumes signed-in or signed-out. An
account that has signed in but holds no grant gets a `403` from `GET /v1/staff/me` — the API's
weaker predicate still requires at least one grant — and collapsing that into "signed out" tells a
real person to sign in again, which they then do, successfully, landing in exactly the same place.
`~/session-query.ts` names all four (`anonymous`, `no-capability`, `unreachable`, `signed-in`), and
`unreachable` is separated for the mirror-image reason: an API that is down must not read as "you
are not allowed".

**2. `/login/verify` needs `deferStream: true`, or sign-in silently does nothing.** The redirect
and the `Set-Cookie` come from the same server function and both have to land before the shell
flushes. Without it the route answers `200` with a page and no cookie: the sign-in *appears* to
work and the browser stays anonymous. `apps/web` carries the same line for the same reason.

**3. The navigation needs its own `<Suspense>` boundary.** An async read outside a boundary does not
suspend SSR — it renders with the value still undefined and the stream never revisits it, so the
header would show ZERO links for a holder of all nine capabilities while every page stays reachable
by URL. The resource's own `deferStream` is not enough; the boundary is what makes the render
wait.

**4. A confirmation must outlive the state change it causes.** A successful ruling closes the
appeal, so an outcome banner rendered INSIDE the `state === "open"` / `decidable` branch would stop
rendering the instant it was earned, and the reviewer would read *"this appeal was already upheld"*
— the sentence written for somebody else's decision. The banner sits above the branch on both
decision pages, and the e2e suite holds it.

**5. On the no-JS path the ten recovery codes ride a framework cookie.** SolidStart answers a native form POST with a 302 and the action's return value in a `flash` cookie
marked `Secure` and `HttpOnly`, consumed by the next render. The hydrated path — the normal one,
since this app ships a runtime — returns them in the RPC response and touches nothing else. It is
not a leak to Ever Now (the server keeps only SHA-256 hashes, and `HttpOnly` excludes every script), but
it is a copy on the person's disk that they did not choose, and D99 deserves it written down rather
than discovered. The structural mitigation is unchanged: the codes are shown once and nothing can
show them again.

**Suspension suspends** (§5.4). `crates/api/src/auth.rs::refuse_suspended` is called from the three lanes D78 §2
names — the claim, the bid and the listing mutation — and from nowhere else. Reads, the dashboard
and sign-in stay open, because a suspended person must still be able to see what happened and read
the reason. A suspend button writing a column nobody read would have been a lie in the UI.

## 6A. Six guards on the staff surfaces

Each guard is stated with the shape of the failure it prevents, because in every case a test that
looked right was the thing that would be wrong first.

**1. The factor's failure budget is committed before the refusal.** `ever_now_auth::staff`'s
`verify_code` counts a wrong code by writing `failed_attempts` into the caller's transaction. A route
that returns that error through `?` drops the transaction un-committed, so Postgres rolls the
increment back and D97 §1.3's five-guess budget becomes unbounded — with no rate limiter in front of
it. A store-level suite cannot see this, because it COMMITS after each attempt. All three routes —
`/2fa/verify`, `/2fa/recover`, `/2fa/enrol/confirm` — go through `refuse_and_keep_the_count`
(`crates/api/src/staff.rs`), which commits the count and only then refuses; a failed commit is logged
and does not change the answer, for the same reason `record_denial` does not swap a `403` for a
`503`. The tests drive wrong codes over the assembled router and count the `429`s.

**2. `SameSite=Strict` is not a CSRF defence on a site with siblings.** SameSite is scoped to the
registrable domain, so every subdomain of the same registrable domain is same-site with the admin
origin and its forms would carry `ever_now_admin_session`. Every mutation here is a native
`<form method="post">` and SolidStart checks no origin, so without a gate a cross-origin POST reaches
the handler unchanged: a capability granted to an attacker-chosen account, audited as the victim's
own act. The same shape would reach suspension, tier promotion, moderation decisions, appeal
rulings, and `beginEnrolmentAction`, which takes no fields and supersedes all ten recovery codes — a
one-request lockout of the only account holding every scope. `apps/admin/origin-guard.mjs` is one
gate in front of every path, shared verbatim by `serve.mjs` and the dev server so the two cannot
drift. `Sec-Fetch-Site: same-site` is REFUSED, not accepted: that is the sibling case itself.

**3. A save that does not carry the held bytes withdraws them.** A held revision stays decidable
until something supersedes it. If only a NEW version superseded it, clearing a held bio would leave
the held bytes in the queue and an approval would republish content its own author had deleted.
Catching only the literal clear is not enough: a held field's LIVE value is the old one, so clearing
a held bio makes `submitted` and `live` both `None` and the save reads as a no-op. Hence the broader
rule — **there is no owner read that returns a held revision**, so the editor shows the live value
and whatever the seller saves next is their real intent. Withdrawals run BEFORE the records in the
same transaction, or `withdraw_open` would supersede the revision that save just filed.

**4. A rejected link cannot be relitigated by re-adding it.** The replay is keyed on
`(surface, subject_id, digest)`. A link's subject is the row's ULID, which `replace_links` mints
afresh whenever the destination did not survive the previous save — so on that key alone the
reviewer's rejection would be unreachable, the model asked again, and the destination published. A
bio cannot hit this because its subject IS the handle. `p_moderation.submission.subject_owner`
(migration `20260903190000_submission_owner.sql`) is the second key, and `prior_decision` orders the
exact subject first so nothing about the bio changes.

**5. A link's LABEL is screened on its own.** AUP §8.1 — which D85 §a adopts verbatim — opens
*"every submission is screened before it goes public"*. The sixty characters rendered beside a
destination on a public seller card are user-authored, and a length and control-character check is a
formatting rule, not a content policy. A link is one submission with two user-authored parts, so the
label is its own submission on a derived subject (`{link_id}#label`, `subject_kind = "link.label"`)
— derived because `submission_one_open` permits one open version per `(surface, subject_id)` and a
held label must not supersede a held destination. A held label leaves a cleared destination live,
and a held destination leaves an already-cleared label alone.

**6. The admin e2e suite runs in CI.** `tools/preflight.sh` runs vitest, `turbo.json` has no `e2e`
task, and the web Playwright jobs filter on `@ever-now/web`, so the staff desk's browser-level proof
needs its own job: `e2e-admin` ("end-to-end (staff desk)"). It passes `--report`/`--manifest`
explicitly because `tools/check-e2e-run.mjs` defaults to `apps/web` — a default that silently pointed
at another app's report would bless a run that never happened.

## 7. Deploy artefacts

### 7.1 `deploy/docker/admin/Dockerfile`

Follows `deploy/docker/web/Dockerfile` line for line, changing only what must change: corepack pin
`pnpm@10.34.5`, the `VERDACCIO_REGISTRY` build arg, `pnpm install --frozen-lockfile --filter
"@ever-now/admin..."`, `pnpm --filter @ever-now/admin build`, `pnpm --filter @ever-now/admin deploy --prod
--legacy /out`, then a `node:24-alpine` runtime with tini, `USER node`, `PORT=3000`. `EVER_NOW_API_URL` is
required at runtime for the same reason the web image needs it.

### 7.2 `.github/workflows/k8s-build.yml`

One matrix entry, sized like the web build (a `vite build`, not a Rust compile):

```yaml
- image: ever-now-admin
  dockerfile: deploy/docker/admin/Dockerfile
  target: ""
  cache: ever-now-admin
  runner: ${{ vars.RUNNER_LINUX_X64_8 || vars.RUNNER_LINUX_X64_4 || 'ubuntu-latest' }}
```

Its own `cache` ref — the two Rust images share one because they are the same builder stage; the admin
shares a stage with nothing. Tags come out as `ghcr.io/ever-co/ever-now-admin:{dev|stage|prod}` and
`:sha-<commit>` from the existing `steps.t` branch mapping, unchanged.

### 7.3 GitOps

Per environment, the deployment's GitOps manifests gain:

- an admin Deployment beside the web one — image `ghcr.io/ever-co/ever-now-admin:{dev|stage|prod}`,
  port 3000, and probes on a path the admin serves unauthenticated: **`/robots.txt`**, which the admin
  has and which is the same path the web deployment probes, so the two stay comparable;
- a Service, port 3000 -> `http`;
- an Ingress for `now-admin-dev.ever.co`, `now-admin-stage.ever.co`, `now-admin.ever.co`, built like
  the web Ingress (TLS terminates at the edge, so there is no `tls:` block);
- `EVER_NOW_ADMIN_URL` (`https://now-admin-dev.ever.co`, `…-stage…`, `https://now-admin.ever.co`) in
  the ConfigMap. The staff magic link **must** land on the admin origin; a link landing on
  `now.ever.co` would set the session cookie on the wrong origin and the flow would silently fail;
- `ever-now-admin` in the image updater's image list, tracked by digest like the other images.

## 8. Test plan — every behaviour, with the control that proves the test can fail

Constitution VII: *"Every absence assertion needs a known-good control."* Real Postgres throughout.

### 8.1 Scopes and audit

| Behaviour | Assertion | **Control** |
|---|---|---|
| A scope gates its route | `moderation.review` holder gets `403` on `/v1/staff/ledger/entries` | a `ledger.read` holder gets `200` — otherwise a gate that refuses everyone passes |
| `scope.grant` is implied by no other (D82 §2) | a holder of the **other seven** gets `403` on `POST /v1/staff/scopes` | a `scope.grant` holder gets `200` |
| Revocation is immediate | revoke, then the next call is `403` | the same call `200`s immediately before the revoke |
| Allowed actions are audited (D82 §3) | one `staff_audit` row, with the scope, actor, target, time | `GET /healthz` writes **none** — proves the counter is not counting every request |
| Denied actions are audited | a denial writes a row with `outcome='denied'` | an unauthenticated probe writes **none** (no actor to attribute) |
| The audit is append-only | `UPDATE`/`DELETE` on `staff_audit` raise | `INSERT` succeeds |
| An unknown scope is unstorable | inserting `'ledger.write'` violates the CHECK | inserting `'ledger.read'` succeeds |

### 8.2 2FA

| Behaviour | Assertion | **Control** |
|---|---|---|
| Enrol-before-effect (D97 §1) | granted scope, no `enrolled_at` -> `403` | the same account after enrol + verify -> `200` |
| The enrolment lane is reachable while inert | `POST /v1/staff/2fa/enrol` works with a grant and no factor | an account with **no grant at all** gets `403` there |
| Codes are shown once (D99) | the raw codes appear in the enrol response and in **no** later response or row | the hashes verify against the raw codes — proves they were really stored |
| Acknowledgement gates enrolment (D99) | `enrolled_at` is NULL until confirm with `codes_acknowledged: true` | confirm with the flag set -> non-NULL |
| A recovery code is single-use | replaying a used code -> `401` | a second, unused code -> `200` |
| TOTP is RFC-correct | the RFC 6238 vectors verify | a code from a step outside the ±1 window is refused |
| Replay defence | a code accepted at step N is refused at step N | a code for step N+1 is accepted |
| The seed is encrypted at rest (D97 §1.1) | the plaintext seed bytes do not occur in `secret_cipher` | decryption **with the right key** returns the seed; with a different key it errors (AEAD) |
| The seed is bound to its account | a ciphertext copied to another account fails to decrypt (AAD) | it decrypts on its own row |
| Staff TTL | a staff session older than 12 h -> `401` on a staff route | the **same** session still works on `/v1/me` — proves it is the staff clock, not a dead session |
| Origin boundary | a session minted at `/v1/auth/verify` is refused on staff routes **even with a valid TOTP code** | the same person's session minted at `/v1/staff/auth/verify` is accepted |
| No key, no surface | with `EVER_NOW_TOTP_KEY` unset, every `/v1/staff/*` path is `404` | with it set, the same paths answer `401`/`200` |

### 8.3 The moderation gate

Against a **fake OpenRouter server** (a local `axum` fixture that can answer pass, fail, unsure, 5xx,
malformed JSON, and a hang).

| Behaviour | Assertion | **Control** |
|---|---|---|
| Pass publishes | a benign bio renders on the public card | a `fail` bio does **not** — otherwise a screen that passes everything passes this test |
| Fail holds | held, queued, `moderation.held` emitted | a `pass` in the same test publishes |
| Unsure holds | held (D85 §a: unsure is not a pass) | a `pass` publishes |
| **Outage holds (D85 §3)** | with the fake server returning 500 / timing out / returning garbage, **nothing publishes** and `moderation.screen_unavailable` is emitted | 🔴 **the named control**: the same scenario evaluated with a deliberately weakened guard — `publishes_unless_fail(v) = !matches!(v, Verdict::Fail{..})` — **publishes**. The test asserts the weakened predicate publishes and the real `publishes()` does not. If the control ever stops publishing, the test has stopped testing anything |
| An outage hold is judged later (§4.5.1) | filed during an outage, then a `pass` -> public; a second answer after a `fail` changes nothing | the same bytes, once failed, are never offered again |
| An unconfigured gateway holds | `with_gateway(None)` -> every submission held | with a gateway, a benign submission publishes |
| Every surface is screened | each `Surface` holds on `fail` | each publishes on `pass` — one assertion and one control per surface |
| The tag mint moves no money on a hold (§4.6) | a held tag name -> `409`, `ledger_entry` count unchanged, no tag row | a clean name -> `200`, exactly one entry, the tag exists |
| Evidence is never screened (D85 §5) | submitting an appeal produces **no** `p_moderation.screen` row | a profile bio in the same test **does** produce one — the absence is measured against a positive |
| The policy prefix is byte-identical | two screenings send the same prefix bytes | changing `policy_version` changes them |
| The retention setting is sent (D85 §2) | the fake server records the deny-data-collection field on the request | a fixture with the field stripped fails the assertion — the checker's self-test |
| Priority and SLA (D85 §c) | a §3.1/§3.2/§3.8/§3.9 category -> `priority 0`, `due_at = +24 h` | a §3.5 category -> `priority 1`, no 24 h due |
| The model is fixed | the request body names `openai/gpt-5.6-luna` | a request naming another model fails the assertion |
| Without credit the free model decides (D131) | a 402 for the first model, a `pass` from `z-ai/glm-5.3:free` -> published, and the screen row names the free model | a `fail` from the free model holds; any other failure of the first model never reaches it |
| Approve publishes; reject does not | approve -> the content renders | reject -> still held, with the reason recorded |

### 8.4 End-to-end (constitution VII makes these mandatory for trust flows)

Playwright, in `apps/admin/e2e/`, against the dev-mail door on loopback:

1. **`staff-login.spec.ts`** — magic link -> verify -> `/2fa` enrol -> codes shown -> acknowledge ->
   TOTP -> the desk renders the scopes. **Control:** the same flow stopping before TOTP lands on the
   step-up page, not the queue.
2. **`moderation-queue.spec.ts`** — a held bio appears in the queue -> approve -> the public profile on
   `now.ever.co` renders it. **Control:** reject -> the public profile still does not.
3. **`scope-separation.spec.ts`** — a `moderation.review`-only session sees no ledger nav and gets the
   `403` page on the direct URL. **Control:** a `ledger.read` session sees both.

### 8.5 Gates that must stay green

`tools/preflight.sh` unchanged and passing — in particular `check-crate-tiers.mjs` (which is what
catches a `moderation-ai` -> `model-openrouter` edge), `cargo deny` (the new `reqwest`,
`chacha20poly1305`, `hmac`, `sha1` trees must land inside the existing MIT/Apache allow-list with no new
exception), and `cargo test -p ever-now-db` (any `MigrationChanged` means an applied migration was
edited).

## 9. Where the rulings are silent, and the choice made

| # | The silence | The conservative option taken | Why it is the safe side |
|---|---|---|---|
| 1 | D97 §1 requires "a shorter session TTL" and rules no number | **12 hours**, absolute, no sliding renewal | covers a working day; a forgotten browser does not carry ledger-read authority overnight. |
| 2 | D82 fixes the model, not the identifiers | the eight names in §2.1, closed in both code and a DB `CHECK` | they are D26 §3's four verbatim plus D82's four required; a closed vocabulary fails an unknown scope shut rather than open |
| 3 | Nothing says whether denials are audited | **they are**, with `outcome='denied'` | a denial is the row an incident review actually needs |
| 4 | Nothing says how a scope is revoked | `revoked_at`, never a `DELETE` | the no-removal rule; a vanished grant takes its history with it |
| 5 | D85 does not define "hold" for the tag mint, which a payment creates | **refuse the claim, move no money, queue the name for review** | no ruling authorises taking money for a board nobody can see; a refusal is reversible, a stranded payment is not |
| 6 | D85 does not set a screening timeout or retry policy | **6 s, no retries** | the hold is already the safe answer, so a retry loop buys nothing and makes a slow provider a slow site |
| 7 | D85 §c softens the non-illegal SLA to "a few days" with no number | `priority 1`, `due_at = +7 days`, **shown as "as soon as we can", never as a published number** | D85 §c's entire point is not publishing a promise nobody had to make |
| 8 | Nothing says which origin a staff session may be minted on | a `session.staff` flag; only the staff lane sets it | makes D26 §4's boundary structural instead of conventional |
| 9 | D78 says suspension "stops the buyer buying" and no more | the money/action lanes `403`; reads, dashboard and sign-in unaffected | anything wider would be policy this design invented |
| 10 | Nothing says what happens with no `EVER_NOW_TOTP_KEY` | the whole `/v1/staff` router is **not mounted** — `404` | a staff surface that cannot verify a second factor must not exist; mirrors the `EVER_NOW_DEV_MAIL` posture already in the code |
| 11 | D85 §2's exact zero-retention field name is not verifiable from here | configure it, and make a **recorded live check** part of the acceptance | D85 §2 says a checked configuration is the finding; a name invented here would be an assumption wearing a citation |

## Sources

- [`.specify/memory/constitution.md`](../../.specify/memory/constitution.md) — VII (controls, real
  Postgres, e2e for trust flows), IX (`now-admin.ever.co`), X (honesty in the artefact)
- Specs: [`011-shared-action-authority`](../../specs/011-shared-action-authority/spec.md) (FR-023 closed
  scope vocabulary, FR-059 denial evidence),
  [`019-marketplace-integrity`](../../specs/019-marketplace-integrity/data-model.md) (§4 "no
  `staff`/`is_staff`/`role_tier` column", §9 invariants),
  [`007-identity-magic-link`](../../specs/007-identity-magic-link/spec.md),
  [`012-legal-publication-consent`](../../specs/012-legal-publication-consent/spec.md)
- Code this design extends: [`crates/auth/src/lib.rs`](../../crates/auth/src/lib.rs),
  [`crates/api/src/auth.rs`](../../crates/api/src/auth.rs),
  [`crates/api/src/lib.rs`](../../crates/api/src/lib.rs),
  [`crates/api/src/plugins.rs`](../../crates/api/src/plugins.rs),
  [`crates/db/src/outbox.rs`](../../crates/db/src/outbox.rs),
  [`crates/db/migrations/README.md`](../../crates/db/migrations/README.md),
  [`crates/plugins/profiles`](../../crates/plugins/profiles/) and
  [`crates/plugins/notify`](../../crates/plugins/notify/) (the plugin-schema and outbox-consumer
  patterns this follows)
- Deploy: [`deploy/docker/web/Dockerfile`](../../deploy/docker/web/Dockerfile),
  [`.github/workflows/k8s-build.yml`](../../.github/workflows/k8s-build.yml),
  [devops-and-deploy.md](devops-and-deploy.md)

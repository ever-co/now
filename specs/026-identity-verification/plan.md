# Implementation Plan: Opt-in identity verification and the ID-verified badge

**Spec**: [spec.md](spec.md)

**Input**: D102 (opt-in, seller-paid Stripe Identity); the spec above.

**Approval gate**: This is a design package, not permission to implement. The MUST-CONFIRM price
callout, GATE-026-001..004, COUNSEL-026-001 and the requirements checklist block every task that
takes money or turns the flag on. Phases 1–5 can be built flag-off; phase 6 cannot start until the
price is read from Stripe's own pricing page and recorded in `research.md`.

## Summary

Add one fixed-price, seller-paid checkout line item (`Kind::Identity`) through the existing checkout
crate, booked like the Activation SKU. On booking, a new `identity` plugin publishes
`identity.verification_paid`; the worker begins a Stripe `VerificationSession` through a rail-neutral
seam and stores the reference. Stripe's `identity.verification_session.*` webhooks (and a pull
reconciler) drive a small state machine keyed by **account**. `verified` raises the wallet tier to 1,
bumps the profile version and emits one outbox event; the badge is one additive boolean on the public
profile snapshot and the board entries, rendered positive-only. Everything sits behind
`EVER_NOW_IDENTITY_VERIFICATION=1` and a price that ships unset.

## Technical Context

**Language/Version**: pinned Rust workspace (axum, sqlx, tokio); TypeScript/SolidStart web; Playwright.

**Primary Dependencies**: `crates/checkout` (intent, quote, prepare, booking, disclosures, sessions,
notifications, sweep), `crates/contracts/payments` (rail seam), `crates/plugins/payments-stripe`
(`async-stripe 1.0.0-rc.8`, exact — D67), `crates/plugins/payments-fake`, `crates/plugins/wallet`
(`set_tier`, `guard_hours`), `crates/plugins/profiles` (profile version), `crates/api` (`/v1/my/*`,
staff routes, webhooks), `crates/worker`, `apps/web` (settings page, profile card, board row).

**Storage**: one new plugin schema `p_identity` (D70) with one table; one additive widening of the
`checkout_intent.kind` CHECK; no change to `p_wallet` columns (both `id_verified_at` and `tier`
already exist). No document data anywhere.

**Testing**: Rust unit + property tests (policy, state machine, quote), real-Postgres integration
(booking, idempotent deliveries, sweep, reissue control), webhook routing tests with fixtures for all six
Stripe event types plus an unknown-type control, web unit tests (panel per state, badge markup, escape),
Playwright on the fake rail (every state, absence with control), one Stripe test-mode e2e in the checkout
posture, the existing Lighthouse/axe/byte-budget gates.

**Target Platform**: existing API / worker / web images; self-host Compose unchanged (the fake rail
implements the seam; the feature is off by default).

**Performance Goals**: no change to public-page Lighthouse/TBT (SC-007); the badge is server-rendered
markup plus page-scoped CSS; the profile/board queries gain one indexed lookup by account id.

**Constraints**: no price in code; no Stripe type across the seam (D67); no rail call inside a
transaction; no `kind` in `WHERE`/`ORDER BY` (D50) — the badge does not filter or rank; positive-only
badge (018 FR-060); `app.css` untouched (32,768 B inline ceiling; lane-collision file); no removal of
any route, copy, test or config; `unwrap()` denied by lint.

**Scale/Scope**: one panel, one SKU, one plugin, one seam, six webhook arms, two public fields, two
render sites, one staff route. Bounded by design.

## Constitution Check

*GATE: must pass before phase 1 and be re-checked after phase 4.*

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | `crates/plugins/identity` owns the record and its schema (D21, D70); it publishes events and returns effects; it imports no other plugin. The wallet consequence is invoked by the composition root (api/worker), as `staff_ops` invokes `set_tier` today. | PASS |
| II. Permissive licences | No new crate. `async-stripe` rc.8 stays exact (D67); if `VerificationSession` is missing from the pin, the adapter uses the crate's raw request path rather than bumping. | PASS |
| III. Money path is privileged | One `Kind` on the existing intent; `SettlePlatform` allocation; capture + ledger + outbox in one transaction via the existing booking; the rail call is outside the transaction with `ever_now_rail_call` bookkeeping. One refund shape (FR-031). No `f64`, minor units only. | PASS |
| IV. Real-time, never hydrated | The settings panel is server-rendered per state; the badge follows the profile version and the existing live patch; Stripe's page is hosted (no embedded modal, no runtime). | PASS |
| V. Measured performance | SC-007 measured before/after with the same corpus; CSS in page-scoped sheets; byte-budget check stays green. | PASS pending measurement |
| VI. Spec first, approved | This package; the flag and the unset price make "built" and "offered" two different facts. | PASS |
| VII. Done = spec + docs + tests | Tasks bind every FR to a test with a control (SC-001, SC-005, SC-012 have explicit dirty controls). | PASS |
| VIII. Self-hostable | The fake rail implements the seam; Compose boots with the feature off; Stripe is additive. | PASS |
| IX. One domain, one action layer | `/v1/my/identity*` beside `/v1/my/wallet`; staff route under `/v1/staff` (D82 scope); the admin app only renders. | PASS |
| X. Honesty in the artefact | Copy re-tensed until the flag is on (FR-040); every state has a sentence; refusals name reasons; `offered: false` names why. | PASS |
| No invented decisions | Price, agents, expiry, first-sale gate, chargeback consequence are explicit gates; defaults fail closed. | PASS |
| Additive / no removal | Widened CHECK, new variant, new fields, new files; nothing deleted; the D91 (a) copy is replaced, not removed. | PASS |

## Architecture

```text
seller (human, handle, activated) ── /dashboard/settings ── GET /v1/my/identity ──► composition root
                                             │                                        │ reads: policy (env), p_identity by account,
                                             │                                        │        rail capability, kind (profiles)
                                             ▼
                                   POST /v1/my/identity/opt-in
                                             │  refusals FR-003/004 first, then
                                             ▼
                              checkout::prepare(Kind::Identity)  ──► quote_identity(policy) ──► checkout_intent (capture, fee 0)
                                             │
                                             ▼  (existing) /pay/{id} → Payment Element / hosted → webhook → booking
                              booking(Kind::Identity) ──► identity plugin: begin(...) → effects:
                                                             SettlePlatform(purpose=identity_verification)
                                                             + row p_identity.verification (awaiting_check)
                                                             + event identity.verification_paid
                                             │
                         (worker, post-commit) ▼
                     rail.identity().begin_verification(entity, account, checkout, return_url, key)
                                             │  outside any tx; ever_now_rail_call retries
                                             ▼
                     p_identity.verification.rail_ref = vs_…, hosted_url = https://verify.stripe.com/…
                                             │
        Stripe hosted page ◄─── seller ◄── Settings "Continue to Stripe"
                 │
                 ▼ identity.verification_session.{processing|verified|requires_input|canceled|redacted}
        /v1/webhooks/stripe (platform audience) ──► webhook::route ──► NotificationKind::Identity(kind)
                                             │
                                             ▼ notifications::act ──► identity::apply(event) in ONE tx:
                                                 state edge (FR-016) · wallet.mark_id_verified (tier≥1)
                                                 · profiles.bump_version · outbox identity.verified
                                             │
        sweep (60 s) ── inspect_verification on stale awaiting/processing ──► same apply()
                                             │
                                             ▼
        GET /v1/profiles/{h}  +  board entries  ──► id_verified (by account id) ──► profile card pill · board row pill
        staff: POST /v1/staff/accounts/{id}/identity/revoke (reason) ──► apply(revoke) ──► tier 0 · version bump · outbox
```

### 1. Plugin boundary

`crates/plugins/identity` (manifest id `identity`, capabilities `DbOwnSchema`, `MoneyPropose`) owns
`p_identity.verification` and the pure functions `begin(request) -> Effects` (what a booking applies)
and `transition(row, event) -> Option<Transition>` (the FR-016 state machine, pure, property-tested).
It knows nothing about Stripe, the wallet or profiles. The composition root (`crates/checkout` for
booking and notifications, `crates/api` for reads, staff and the opt-in, `crates/worker` for the rail
call and the sweep) wires the consequences.

### 2. Rail seam

`crates/contracts/payments`: a new trait `IdentityRail { begin_verification, inspect_verification }`
and an accessor on `CheckoutRail` (`fn identity(&self) -> Option<&dyn IdentityRail>`; `None` means
`rail_unsupported`). New `NotificationKind::Identity(IdentityEventKind)`. The Stripe plugin
implements it in a new module `identity.rs`; the fake in its existing state map with the deterministic
outcome from checkout metadata. No stripe type crosses the trait (D67).

### 3. Checkout

`Kind::Identity` beside `Activation`: `quote_identity(policy, existing_live_record, kind)` (fixed price,
fee zero, capture lane; refused for a live record or a non-human kind), a `prepare` arm, a `booking`
arm calling the identity plugin, `disclosures::for_identity(charged)` (authorisation + "not refunded if
the check fails or is not completed"), the hosted session label "Identity verification". The
`checkout_intent.kind` CHECK is widened by an additive migration.

### 4. Reads and writes

- `GET /v1/my/identity` → `{ offered, reason?, state, price_minor?, currency, hosted_url?,
  verified_since?, error_category?, last_updated }` — `private, no-store`.
- `POST /v1/my/identity/opt-in` → the checkout URL (`/pay/{id}?t=…`), `409` with the state, `422` with
  the eligibility reason, `503` when not offered.
- `POST /v1/staff/accounts/{id}/identity/revoke { reason }` → D82 scope, audit row, `422` without reason.
- Public: `id_verified` + `id_verified_since` on `GET /v1/profiles/{handle}`; `id_verified` on board
  entries. Both resolved by account id at the composition root, never from `p_wallet`.

### 5. Web

- `apps/web/src/server/my.ts`: `identity()` reader and `optInIdentity()` action (the `wallet()` /
  `setPaused()` pattern: 401/409 fold, everything else throws).
- `apps/web/src/routes/dashboard/settings.tsx`: one `IdentityPanel` rendered only when `offered`; one
  sentence per state from a table in `apps/web/src/identity/view.ts` (unit-tested per state).
- `apps/web/src/profile/view.ts` and `apps/web/src/routes/tag/[slug].tsx`: the pill, positive-only;
  CSS in `routes/profile.css` and the board's page sheet — **never `app.css`**.
- `apps/web/src/routes/docs/how-it-works.tsx`: the one ruled sentence about what the badge means.

## Project Structure

### Documentation (this feature)

```text
specs/026-identity-verification/
├── spec.md                  # approved behaviour and stable FR/SC ids
├── plan.md                  # this file
└── research.md              # MUST-CONFIRM readings: price, billing unit, selfie, entity enablement, date
```

### Planned source/test surfaces (targets to confirm at implementation time)

```text
crates/contracts/payments/src/
├── lib.rs                               # IdentityRail trait, IdentityEventKind
└── checkout.rs                          # NotificationKind::Identity, CheckoutRail::identity()

crates/plugins/identity/                 # NEW plugin (D21/D70)
├── Cargo.toml
├── migrations/<ts>_identity_schema.sql  # p_identity.verification, partial unique on live states
└── src/lib.rs                           # MANIFEST, IdentityPolicy::from_env (no default price),
                                         # begin(), transition() state machine, events, tests

crates/db/migrations/<ts>_checkout_kind_identity.sql   # widen checkout_intent.kind CHECK (additive)

crates/checkout/src/
├── store.rs        # Kind::Identity
├── quote.rs        # quote_identity
├── prepare.rs      # Kind::Identity arm (eligibility read: kind, activation, live record)
├── booking.rs      # Kind::Identity arm → identity::begin effects
├── disclosures.rs  # for_identity
├── sessions.rs     # "Identity verification" label
├── notifications.rs# NotificationKind::Identity → identity apply (one tx, wallet + profiles + outbox)
└── sweep.rs        # stale awaiting/processing read-back

crates/plugins/payments-stripe/src/
├── identity.rs     # VerificationSession create/retrieve behind IdentityRail (no stripe type public)
└── webhook.rs      # identity.verification_session.* arms (+ unknown identity.* → Unhandled control)

crates/plugins/payments-fake/src/lib.rs  # IdentityRail impl; identity_* notification vocabulary

crates/plugins/wallet/src/store.rs       # mark_id_verified (tier ≥ 1), clear_id_verified (tier 0)

crates/api/src/
├── identity.rs     # GET /v1/my/identity, POST /v1/my/identity/opt-in
├── staff_ops.rs    # revoke_identity (+ route in staff.rs)
├── profiles.rs     # id_verified, id_verified_since (by account id)
├── board.rs        # id_verified on entries
└── main.rs         # EVER_NOW_IDENTITY_VERIFICATION / price / capability → offered + boot log

crates/worker/src/  # identity.verification_paid → begin_verification under ever_now_rail_call; lapse pass (unset → no-op)

crates/integration-tests/tests/identity.rs   # booking, idempotent deliveries, sweep, reissue control, refusals

apps/web/src/
├── server/my.ts                 # identity(), optInIdentity()
├── identity/view.ts (+ .test.ts)# state → sentence/control table; badge markup + esc
├── routes/dashboard/settings.tsx# IdentityPanel behind `offered`
├── profile/view.ts              # pill on the card (positive-only)
├── routes/tag/[slug].tsx        # pill in the seller cell
├── routes/profile.css           # pill rules (NOT app.css)
└── routes/docs/how-it-works.tsx # the one sentence

apps/web/e2e/
├── identity.spec.ts             # fake rail: absence-with-control, every state, badge on profile + board, revoke
└── checkout/identity.spec.ts    # Stripe TEST mode: one real verification (SC-011), skipped-by-name without keys

apps/admin/src/routes/accounts/[id].tsx  # identity state + revoke form beside the tier select
docs/architecture/checkout-and-webhooks.md, docs/product/money-and-fees.md  # additive sections
```

**Structure decision**: a new plugin rather than a table in the wallet plugin, because the record's
lifecycle (checkout → rail session → webhook state machine → revocation) is not wallet-shaped and the
wallet must stay the single owner of tier/guard; the composition root applies the consequence exactly as
it already does for staff tier changes.

## Data model

```sql
CREATE SCHEMA IF NOT EXISTS p_identity;
CREATE TABLE p_identity.verification (
    id                TEXT PRIMARY KEY,                       -- ULID
    account_id        TEXT NOT NULL REFERENCES account (id),  -- D71 named exception, as p_payments_stripe does
    checkout_id       TEXT NOT NULL,                          -- referenced by value (plugin isolation)
    rail              TEXT NOT NULL,
    rail_ref          TEXT,                                   -- vs_… once begin() answered; never public
    hosted_url        TEXT,                                   -- Stripe's page; never public, never logged
    state             TEXT NOT NULL CHECK (state IN ('pending_payment','awaiting_check','processing',
                                                     'requires_input','verified','canceled',
                                                     'failed_to_start','revoked','lapsed')),
    last_error_code   TEXT,                                   -- Stripe last_error.code ONLY (FR-034)
    created_at        TIMESTAMPTZ NOT NULL DEFAULT now(),
    paid_at           TIMESTAMPTZ,
    began_at          TIMESTAMPTZ,
    verified_at       TIMESTAMPTZ,
    revoked_at        TIMESTAMPTZ,
    revoked_by        TEXT,
    revocation_reason TEXT,
    redacted_at       TIMESTAMPTZ,
    updated_at        TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- One live record per account; history rows keep their states.
CREATE UNIQUE INDEX verification_one_live_per_account ON p_identity.verification (account_id)
    WHERE state IN ('pending_payment','awaiting_check','processing','requires_input','verified');
CREATE UNIQUE INDEX verification_rail_ref ON p_identity.verification (rail, rail_ref) WHERE rail_ref IS NOT NULL;
CREATE INDEX verification_stale ON p_identity.verification (updated_at) WHERE state IN ('awaiting_check','processing');
```

Additive migration on core: widen `checkout_intent.kind` CHECK to include `'identity'` (drop + re-add
the named constraint; no row changes; old migrations untouched).

## Failure ordering

### Opt-in

`session → handle → activated → not suspended → kind = human (GATE-026-001) → no live record →
policy offered (flag ∧ price ∧ rail capability) → prepare intent (idempotent on fingerprint) → respond
with checkout URL`. Nothing is written before the last step; every refusal is a table row in the API test.

### Booking (webhook says paid)

`existing checkout booking → identity::begin effects → SettlePlatform + row (awaiting_check) + outbox
identity.verification_paid → commit → (worker) begin_verification outside tx → store rail_ref + url`.
A `Permanent` failure after the configured attempts → `failed_to_start` → one refund (FR-031) with the
checkout's idempotency key.

### Identity delivery

`verify signature (Stripe plugin) → event-table claim (replay guard) → route → find record by rail_ref,
else by metadata.checkout_id → account mismatch? refuse, audit → transition(state, event) → None?
record ignored → Some: one tx { row · wallet · profile version · outbox } → commit → ack`. The read-back
sweep enters at "find record" with the inspected status and takes the same path.

### Revocation

`D82 scope → reason present → record is verified|processing|requires_input → one tx { revoked ·
wallet.clear_id_verified (tier 0) · profile version · outbox identity.revoked · audit } → commit`.

## Test strategy

- **Unit / property (Rust)**: `IdentityPolicy::from_env` (unset price → `None`, never a default; a
  control that a set price parses); `transition()` over every (state, event) pair (SC-004); `quote_identity`
  (fee zero, price = policy, refusals); webhook routing for six event types plus `identity.something_else`
  → `Unhandled` control; `for_identity` disclosures contain "not refunded".
- **Real Postgres (integration)**: booking writes SettlePlatform + row + outbox atomically; two
  deliveries of one `verified` event → one tier change, one version bump, one outbox row (SC-003); sweep
  applies a read-back once; reissue control (SC-006) — retire + reissue a handle, assert no badge/tier;
  refusal table writes no intent (SC-010); revoke → tier 0 + audit.
- **Privacy scan**: the 018 public-field scan extended with identity fixtures and a deliberately-leaking
  control (`rail_ref` injected into a projection turns it red) (SC-005).
- **Web unit (vitest)**: panel per state (US5 table); badge markup escapes and carries the accessible
  name; unverified renders nothing (with a verified control in the same test file).
- **Playwright, fake rail**: flag off → no panel (control: flag on → panel) (SC-001); opt-in → `/pay/{id}`
  shows "Identity verification" and the configured price string (SC-002); fake `identity_verified` →
  Settings `verified`, badge on `/@{handle}` and on the board row, wallet tier 1 / guard 24; `requires_input`
  → category + retry link; revoke → badge gone at a new profile version; axe on both pages (SC-008).
- **Playwright, Stripe test mode** (`playwright.checkout.config.ts` posture): one real verification
  (SC-011); skipped loudly by name without keys, and `check-e2e-run.mjs` refuses a report with skips.
- **Measurement**: `tools/measure.mjs` median-of-N before/after on `/@{handle}` and a board (SC-007);
  `check-css-inline.mjs` green; `app.css` byte count unchanged.
- **Honesty grep**: both fixtures of SC-012 (future-tense copy while the flag is off; present tense once
  on), so turning the flag on without re-tensing the copy fails a test.

## Observability

- Metrics: opt-in prepared/refused by reason; `begin_verification` outcome by class; deliveries by
  event kind and outcome (`applied`, `ignored:*`, `mismatch`); sweep read-backs; verified count; revoked
  by reason; `offered:false` reason at boot.
- Logs: correlation id, account id (private logs only), state before/after, event id, reason code —
  **never** `hosted_url`, `rail_ref` in public logs, `last_error.reason`, or any document field.
- Alerts: `failed_to_start` > 0 in an hour (a refund is being issued for a check Ever Now could not start
  — a configuration problem before it is a seller's); `mismatch` > 0 (someone is replaying sessions
  across accounts).

## Rollout and rollback

1. Land contract + plugin + fake rail + config, flag off, price unset (phase 1). `offered: false`
   everywhere; the boot log says `price_unset`.
2. Land checkout kind + worker begin + Stripe adapter + webhook arms (phases 2–3), still off.
3. Land badge + tier + staff revoke + settings panel + e2e (phases 4–5), still off; SC-001 proves the
   absence in every environment.
4. **Read the price from Stripe's pricing page**, record it in `research.md`, set
   `EVER_NOW_IDENTITY_PRICE_MINOR` per environment in the deployment configuration, counsel signs
   (D81), run SC-011 in test mode on stage.
5. Flag on: dev → stage → prod by the normal cascade, **with the copy re-tensed to the present in the
   same change** (FR-040/SC-012).
6. Rollback: flag off hides every surface at once and refuses new opt-ins; records already `verified`
   keep their tier (a promise made is kept); in-flight `awaiting_check`/`processing` records still
   receive their webhooks and apply, so a seller who paid is never stranded by a rollback. No destructive
   migration; the widened CHECK stays.

## Approval-gate stop points

- **MUST-CONFIRM price** blocks step 4 and every `EVER_NOW_IDENTITY_PRICE_MINOR` value.
- **GATE-026-001** blocks removing the `kind = human` refusal.
- **GATE-026-002** blocks setting `recheck_after_days`.
- **GATE-026-003** blocks flipping `first_sale_required`.
- **GATE-026-004** blocks FR-030's auto-revoke leaving PROPOSED (it ships enabled as the fail-closed
  reading; a ruling may reverse it).
- **COUNSEL-026-001** blocks any live-mode charge.

No implementation milestone may replace these gates with a convenient constant — least of all the price.

## Complexity Tracking

| Addition | Why needed | Simpler alternative rejected because |
|---|---|---|
| A new plugin (`identity`) | The record has its own lifecycle and schema; D21/D70 make it a plugin. | A table in the wallet plugin would make the wallet own a rail session's state machine and a checkout's aftermath — two owners for one row. |
| A new rail trait (`IdentityRail`) | Stripe Identity is a different API surface from payments; the fake must implement it for e2e. | Reaching into the Stripe plugin from the worker would put a Stripe type in a public signature (D67). |
| A `Kind::Identity` on the intent | The seller pays through the one checkout; the intent already carries kind, amount, disclosures, idempotency. | A bespoke "pay for verification" route would be a second money path with its own webhook handling — exactly what the checkout crate exists to prevent. |

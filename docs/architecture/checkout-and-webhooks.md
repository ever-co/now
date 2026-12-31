# Checkout and webhooks — the buyer surface, the Stripe rail, and payment-creates-the-account

> The decision log is the law; every choice below names the ruling it satisfies. Where this doc and
> a ruling disagree, the ruling wins and this doc is wrong. Rulings: **D2, D30, D32, D55, D66, D67,
> D72, D76, D77, D78, D79, D80, D81, D83, D86, D89, D90, D91, D92, D93**, plus the rule that payment
> creates the account: buyers get an account after buying time, sellers after paying for a rank
> claim; the email is collected during payment. Constitution III (money path is privileged), repo
> rules 2.1 (every absence assertion has a control) and 2.2 (balance is not idempotency).
>
> Status: **built and proved end to end against real Stripe TEST mode** — backend, web surface,
> and the Playwright suite of §11.4. §0.1 lists the properties that keep a checkout from losing or
> stranding money and where each lives; §0.2 the guards around the money and the abuse surface.

## 0. What this page covers, in one paragraph

A purchase goes through the **one checkout entry** the rulings ask for (`POST /v1/checkout/intents`).
Stripe's **Payment Element** is mounted on the bid sheet, the claim form and the activation page
(D83). The **webhook** is the authority that mints the account and books the purchase (D83 §3). The
instrument and the payee live in the Stripe plugin's own schema. `StripeRail` is wired into both
binaries behind `EVER_NOW_RAIL=stripe`, and the worker closes the loop: capture on win, release on
outbid, refund on refusal (D76), transfer to the seller's Express account at window close plus the
tier guard (D91/D92). It runs in **Stripe TEST mode** until D81's counsel gate lifts — the live path
exists and is switched off by configuration.

## 0.1 The properties that keep money from being lost or stranded

Each row says where the property lives, and the ones with a test name are the ones a regression
goes red on.

| # | property | where |
|---|---|---|
| 1 | captured money on a non-`pending` checkout is adopted and refunded, never `ignored` | `booking::stray`; §5.5 note. Test: `a_captured_payment_on_a_closed_checkout_is_adopted_and_refunded` |
| 2 | the fallback never voids under an unlocked state check | `superseding` state, committed before the void; `sessions::start_hosted`; §9.1 |
| 3 | the account is minted from `checkout.buyer_email`, never the browser's | `booking::resolve_buyer`; a rail contact that disagrees is `parked:contact-mismatch` |
| 4 | a signed-out payment may only MINT, never book onto an existing account | `PrepareRefusal::SignIn` at quote, re-checked at booking. Test: `a_signed_out_checkout_for_an_existing_address_is_refused` |
| 5 | no account without money behind it; the sign-in mail never fails the booking | the mint runs in a SAVEPOINT rolled back on a hold-lane refusal; `issue_login` is best-effort |
| 6 | the delivery claim has a real lease | `p_payments_stripe.event.claimed_at`, checked in tx1; `DELIVERY_LEASE_SECONDS` |
| 7 | the sweep inspects and acts by status, never voids on age | `sweep::sweep_once`; §7.3. The launch method set is `["card"]`, stated in `checkout.rs` |
| 8 | every sale's transfer is scheduled at window close + tier guard, amount carried not recomputed | `transfers::run_transfer`; `payout.transfer` |
| 9 | `SettlePlatform` is compensable; any first purchase activates | `compensation_entries` + `money.settle_platform_reversed`; `mark_activated` on every booking |
| 10 | `top_up_minor` exists and is enforced | `RankPolicy.top_up_minor`, enforced on the `standing > 0` branch, with the two fields set apart in the test |
| 11 | one Customer per email, and the anonymous entry is rate-limited | `customer_pending`; `EMAIL_LIMIT` / `IP_LIMIT` / `RATE_WINDOW` in `prepare` |
| 12 | no Stripe vocabulary in the contract crate | `Payees`, `PayeeStanding{can_receive,…}`, `browser_credential`, `PrepareHosted{label,…}`; the neutrality test passes |
| 13 | payout regions | `EntityConfig.payout_countries` + `pays_out_in`; refused at onboarding before any account exists |

Three constraints only a real run exposes, each of which breaks every checkout or every
onboarding when missed:

- **`store::columns!` must list `updated_at`**, because the row parser reads it; the sweep judges a
  stale `superseding` by that column.
- **The activation plugin declares `DbOwnSchema` beside `MoneyPropose`**, because its
  `account.activated` event needs it; without it the applier refuses every activation.
- **The Express account request carries `weekly_anchor`**, which Stripe requires alongside
  `interval: weekly`; without it no seller can onboard.

## 0.2 The guards around the money and the abuse surface

The two independent idempotencies hold (`ledger_idempotency` on `(kind, reference)`,
`ever_now_rail_call` state), the checkout row lock serialises deliveries, and `charge.*` events
route to `Unhandled`, so no charge id can be mistaken for a payment id. Around them:

| # | guard | what holds it |
|---|---|---|
| 1 | **The seller is paid.** `payout.transfer`, scheduled on every win, has a worker arm | `crates/worker/src/lib.rs::transfer`; `checkout_money_completion.rs` asserts the job row says `completed` and, separately, that the handler discharges the ledger credit |
| 2 | **A lost delivery does not lose the purchase.** The pull reconciler books a payment whose webhook never arrived; Stripe's own retry stops after about three days | `worker::sweep_pass`, on its own clock (`SWEEP_INTERVAL`, 60 s) inside the money loop; `RailContext` carries the checkout |
| 3 | **A refused hold is released.** `checkout.void` has a handler, so an outbid hold-lane buyer is not left authorised until Stripe expires the hold | `crates/checkout/src/voids.rs` + the worker's `void` arm, using **`PaymentRail::release`**: `CheckoutRail::void` refuses a HELD payment by contract |
| 4 | **One bad row does not stop the sweep** | a per-row error boundary in `sweep::one`, a `failed` counter, and a worker warning |
| 5 | **A permanent engine refusal is answered `200`**, not `500` | `booking::permanent_refusal` classifies `Invalid`/`NotFound`/`Forbidden` as a refusal (money unwound); storage, races and money invariants stay errors and are retried |
| 6 | **A live rail never opens the direct money lanes.** The question is "is this rail the fake?", not "is this a demo?" | `Composed.fake`, set by the function that builds the rail; `main.rs` reads it |
| 7 | **The anti-card-testing limits hold.** ingress-nginx APPENDS to `X-Forwarded-For`, so hop 0 is attacker-supplied | the RIGHTMOST trusted hop (`EVER_NOW_TRUSTED_PROXY_HOPS`, default 1); a sub-address-stripped rate key (`store::rate_key`, with a matching expression index); `MAX_FAILED_PAYMENT_ATTEMPTS` cancels the payment after three failures |
| 8 | **An activation's answer names no account** (D86) | `checkout::produced` — it says the account activated and names nothing |
| 9 | **The refusal window is enforced, not only disclosed** (D79) | both ends checked in `service::dispute_release`, with a control that the same call INSIDE the window is accepted |
| 10 | **The checkout promises no refund the deployment cannot perform** (D76) | `engine::REFUSAL_REFUND_IS_AUTOMATIC` is the one symbol the mechanism and the copy both read; a test asserts the pairing. The gap is in [ledger-and-money-path.md](ledger-and-money-path.md#checkout-and-refusal) |
| 11 | **Every checkout states its off-session mandate** (D93 (a)): `save_instrument: true` becomes `setup_future_usage: OffSession` | `Disclosures.mandate`, on all three kinds, rendered by `checkout.js` and asserted at both ends |
| 12 | **The Privacy Policy agrees with the D86 disclosure beside it** | `/privacy` §5, "What the other party to a sale is given", and §4 narrowed to processors |
| 13 | **`public_token` guards a stranger's checkout**: without it, `POST /v1/checkout/sessions` would void another buyer's live payment | `crates/api/tests/checkout_token.rs` — wrong token, absent token, and the control for each |
| 14 | **The real-rail proof is attached to a gate** | the `checkout-stripe` CI job; `EVER_NOW_REQUIRE_STRIPE=1` makes absent keys a failure inside it |
| 15 | **The Stripe test reads the variable the credentials file holds** (`STRIPE_PUBLISHABLE_TEST_KEY`) | the test names the variable it uses |

`checkout_flow.rs` serialises its own queue drain (a queue lock per binary) and gives each test one
small pool: its drain claims every due job in a SHARED queue table, so two of its tests running at
once would run each other's movements against the wrong rail, and a `PgPool` cached in a `static`
dies with the runtime that made it.

## 1. The shape

```text
browser ──POST /v1/checkout/intents──▶ api ──create PI (manual|automatic)──▶ Stripe
   │  ◀── client_secret, publishable_key, fees, disclosures ──┘
   │
   ├── Stripe.js Payment Element ── confirmPayment ──────────────────────────▶ Stripe
   │                                                                             │
   │   (browser return: /pay/return — NEVER authority, polls checkout state)     │
   │                                                                             ▼
   │                                       POST /v1/webhooks/stripe  ◀── signed event ──┘
   │                                              │ verify (HMAC v1)  → p_payments_stripe.event
   │                                              │ inspect the PI at the rail ("go and look")
   │                                              │ mint account by email (if none)
   │                                              │ persist customer + payment method
   │                                              │ place_bid / place_claim / activate
   │                                              │   → apply(): ledger + money.rail job
   │                                              ▼
   │                                        checkout_intent.state = booked
   │
worker ── money.rail: authorize(existing_hold=pi) = ADOPT (retrieve+verify), never a 2nd PI
       ── auction.close → Capture{hold_id, rail_ref} → PI capture     (capture on win)
       ── outbid        → ReleaseHold                → PI cancel      (release on outbid)
       ── refusal (D76) → Refund                     → refund         (refund on refusal)
       ── escrow.release→ Settle, then payout.transfer at window close + guard (D92)
       ── refund.updated / charge.refunded → ever_now_rail_event inbox → RefundSettled|RefundFailed
```

Three properties hold everywhere below, and every section is checked against them:

1. **The browser never states a money fact.** Only a verified webhook, or the worker's own rail
   call, moves `checkout_intent` or the ledger. `/pay/return` reads state; it cannot write it.
2. **One PaymentIntent is adopted, never duplicated.** The checkout creates the PI; the worker's
   `authorize`/`capture` **adopts** it by reference. A second PI for one checkout is a defect.
3. **Copy never says money MOVED unless a rail fact says it did.** States are named after facts
   (`authorized`, `paid`, `booked`, `refused`, `voided`, `refunded`); the honest word for the
   interval is "in progress".

## 2. Vocabulary changes (contract and core) — small, and why each

### 2.1 `MoneyCommand` (crates/core/src/ports.rs) — two optional rail references

```rust
Hold    { payer, amount, idempotency_key, #[serde(default)] rail_hold: Option<String> }
Capture { hold_id, payer, amount, idempotency_key, #[serde(default)] rail_ref: Option<String> }
```

- `rail_hold` — the rail's identifier of an authorisation the payer's own interaction already
  placed (the checkout's PI in `requires_capture`). The worker's `authorize` **adopts** it.
- `rail_ref` on `Capture` — the rail's identifier of a PI to capture (if `requires_capture`) or to
  adopt as already captured (if `succeeded`, the automatic-capture checkouts: claims, activation,
  capture-lane bids). **Distinct from `hold_id`**, which is Ever Now's ledger reference and drives the
  hold-consumption legs in `map_capture` and the prerequisite lookup in the dispatcher. A buy-now
  paid through checkout is `Capture { hold_id: None, rail_ref: Some(pi) }`: no hold entry exists in
  the ledger, so no contra-pair is reversed, while the rail captures the pre-authorised PI. Keeping
  ledger truth and rail truth in separate fields is what stops a phantom `holds:pending` leg.
- `#[serde(default)]` so every `ever_now_rail_call.command` and job payload written without the field
  still parses. `rail_op()` is unchanged (the match is exhaustive; no new variant here).

One **new** variant, for D93:

```rust
/// Allocate a captured platform charge to Ever Now's own revenue: no seller, no buyer fee, no
/// seller fee (D93 — the Activation SKU is a platform charge, not a brokered sale).
SettlePlatform { capture_id, payer, amount, purpose: String, idempotency_key }
```

`rail_op()` → `NoneBecause("pure ledger allocation of a platform charge; money moved at Capture")`.
Mapping (`plugin-host/src/apply.rs`, `map_settle_platform`): debit `payable:{payer}` /
credit `revenue:ever_now:{purpose}` (`revenue:ever_now:activation`), one balanced entry, reference
`{idempotency_key}`. `Settle` cannot be reused: it cross-checks `charged − bid` against the 5%
buyer rate and D93 rules **no fee** on this SKU.

The `payer`/`payee` strings stay strings: this extends the documented bridge, not the vocabulary
(§14).

### 2.2 The payments contract (crates/contracts/payments/src/lib.rs)

Rail-neutral additions only — the neutrality test (D30) still passes: no provider type, no
provider status, no fixed window.

```rust
pub struct AuthorizeRequest { …, pub existing_hold: Option<RailRef> }   // adopt, do not create
pub struct CaptureRequest   { …, pub existing: Option<RailRef> }        // capture-or-adopt by ref
pub struct RailHold { …, pub instrument: Option<RailRef>, pub payer_contact: Option<String> }
```

`RailHold.instrument` returns the instrument the rail actually charged (the PI's payment method),
which is how the worker persists it without parsing anything. `payer_contact` is the email the
rail collected, returned as a fact so the account can be minted from what the buyer typed into the
Element, not from what the browser later claims.

A second **optional capability trait** beside `RailOutcomes`, discovered by the composition root
the same way:

```rust
#[async_trait]
pub trait CheckoutRail: Send + Sync + 'static {
    async fn prepare_intent(&self, r: PrepareIntent)  -> Result<PreparedIntent, RailError>;
    async fn prepare_hosted(&self, r: PrepareHosted)  -> Result<HostedSession, RailError>;
    async fn inspect(&self, entity: &PlatformEntity, r: &RailRef) -> Result<Inspected, RailError>;
    async fn void(&self, entity: &PlatformEntity, r: &RailRef) -> Result<(), RailError>;
    fn verify_notification(&self, entity: &PlatformEntity, audience: NotificationAudience,
                           headers: &[(String, String)], body: &[u8])
        -> Result<Notification, NotificationError>;
    async fn onboard_payee(&self, r: OnboardPayee) -> Result<OnboardingLink, RailError>;
    async fn payee_standing(&self, entity: &PlatformEntity, position: &RailRef)
        -> Result<PayeeStanding, RailError>;
}
```

- `PrepareIntent { entity, amount: Money, capture: CaptureMode::{Deferred, Immediate},
  payer: PayerRef, payer_contact: Option<String>, save_instrument: bool, descriptor_suffix:
  Option<String>, metadata: BTreeMap<String,String>, idempotency_key }` →
  `PreparedIntent { reference: RailRef, browser_credential: Secret, browser_key: String,
  mode: RailMode::{Test, Live} }`. `Secret` is a newtype with a redacting `Debug`.
- `Inspected { reference, status: InspectedStatus::{AwaitingPayer, Processing, Held, Captured,
  Cancelled, Failed{reason}}, amount: Money, instrument: Option<RailRef>, payer_account_hint:
  Option<RailRef> /* the rail's customer */, payer_contact: Option<String>, capture_reference:
  Option<RailRef>, metadata }`. Six states are the whole vocabulary the handlers need; a status the
  rail cannot map lands in `Failed{reason: "unmapped:<raw>"}` and is parked, never guessed.
- `Notification { event_id: String, kind: NotificationKind, reference: Option<RailRef>,
  occurred_at, metadata, raw: serde_json::Value }` with
  `NotificationKind::{HoldPlaced, CaptureSucceeded, PaymentFailed, Cancelled, HostedCompleted,
  Refund(RailEventKind), Dispute(RailEventKind), PayeeUpdated, Payout(RailEventKind),
  Unhandled(String)}`. Verification is synchronous and pure (HMAC over raw bytes) — it is the one
  method that must be testable with no network and no clock other than a `now` argument.
- `NotificationAudience::{Platform, Payees}` — see §5.1; the two Stripe endpoints
  sign with different secrets.

The **fake rail implements `CheckoutRail`** (in-memory intents with a fake `client_secret`,
`inspect` over its own state, `verify_notification` accepting a documented fake signature) so
every handler in the API is testable against Postgres with no network, and so the e2e stack that
runs `EVER_NOW_RAIL=fake` keeps working (§10.2).

`PaymentRail` itself is unchanged apart from the two request fields.

### 2.3 Identity (crates/auth)

`pub async fn find_or_create_account(tx, email, now) -> Result<(Account, bool /*created*/)>` —
normalises exactly as `issue_login` (trim + lowercase), `INSERT … ON CONFLICT (email) DO UPDATE
SET email = EXCLUDED.email RETURNING …` so two concurrent webhooks for one address get one row.
Deliberately in the auth crate: the account table is core identity (D12) and the webhook handler
must not write it by hand.

## 3. Tables

### 3.1 Core (`crates/db/migrations/`, new files, registered in `CORE_MIGRATIONS`)

`20260902120000_checkout_intent.sql` — rail-neutral by construction (D30); the action-layer record
of "somebody is paying for X". Core, not plugin: it names auction *and* rank *and* activation
purposes, and plugins may not know each other.

```sql
CREATE TABLE IF NOT EXISTS checkout_intent (
    id                TEXT PRIMARY KEY,                 -- ULID
    public_token      TEXT NOT NULL UNIQUE,             -- 256-bit hex; required to READ state
    kind              TEXT NOT NULL CHECK (kind IN ('bid','claim','activation')),
    surface           TEXT NOT NULL DEFAULT 'element' CHECK (surface IN ('element','hosted')),
    state             TEXT NOT NULL DEFAULT 'pending'
                      CHECK (state IN ('pending','authorized','paid','booked','refused',
                                       'voiding','voided','refunding','refunded',
                                       'expired','canceled')),
    -- who / what
    account_id        TEXT REFERENCES account(id),      -- NULL until minted (or set from session)
    buyer_email       TEXT NOT NULL,                    -- collected at checkout
    seller            TEXT,                             -- bid: handle
    tag TEXT, market TEXT, locale TEXT NOT NULL DEFAULT '', -- claim
    handle            TEXT,                             -- claim by a signed-out seller-to-be
    -- money (D72: amount and currency always together)
    amount_minor      BIGINT NOT NULL, fee_minor BIGINT NOT NULL, charged_minor BIGINT NOT NULL,
    currency          TEXT NOT NULL,
    lane              TEXT NOT NULL CHECK (lane IN ('hold','capture')), -- D1 via Lane::for_duration
    platform_entity   TEXT NOT NULL,                    -- D66: stored, never inferred
    rail              TEXT NOT NULL,
    rail_mode         TEXT NOT NULL CHECK (rail_mode IN ('test','live')),
    rail_ref          TEXT,                             -- the PI (element) or the session (hosted)
    rail_customer     TEXT,                             -- opaque; the rail's payer object
    client_secret     TEXT,                             -- replay of the intents response; never logged
    -- the request's identity (FR-4 / ever_now_core::idempotency)
    idempotency_key   TEXT NOT NULL UNIQUE,
    request_fingerprint TEXT NOT NULL,
    -- consent + disclosures shown (D81/D86/D79/D89/D93 copy obligations)
    tos_version TEXT NOT NULL, privacy_version TEXT NOT NULL, disclosures_version TEXT NOT NULL,
    accepted_at       TIMESTAMPTZ,                      -- the checkbox, timestamped at confirm
    -- outcome
    domain_ref        TEXT,                             -- auction id / slot id / claim row / account
    refusal_reason    TEXT,
    last_failure      TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(), authorized_at TIMESTAMPTZ, booked_at TIMESTAMPTZ,
    closed_at TIMESTAMPTZ, updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS checkout_intent_rail_ref ON checkout_intent (rail, rail_ref);
CREATE INDEX IF NOT EXISTS checkout_intent_pending ON checkout_intent (created_at) WHERE state = 'pending';
```

`20260902120100_account_activation.sql` — `ALTER TABLE account ADD COLUMN activated_at
TIMESTAMPTZ, ADD COLUMN tos_version TEXT, ADD COLUMN tos_accepted_at TIMESTAMPTZ;` — D93's
"activated" is identity state, so it lives on `account`; the *mandate* lives on the rail's customer
row (§3.2), because a mandate is a fact about an instrument on one rail.

`20260902120200_rail_event_inbox.sql` — the persistent twin of `RailOutcomes`:

```sql
CREATE TABLE IF NOT EXISTS ever_now_rail_event (
    id BIGINT GENERATED ALWAYS AS IDENTITY PRIMARY KEY,
    rail TEXT NOT NULL, reference TEXT NOT NULL,
    kind JSONB NOT NULL,                                -- RailEventKind, serde
    occurred_at TIMESTAMPTZ NOT NULL, raw JSONB NOT NULL,
    source_event TEXT NOT NULL UNIQUE,                  -- '{rail}:{event id}' — one row per delivery
    received_at TIMESTAMPTZ NOT NULL DEFAULT now(), acknowledged_at TIMESTAMPTZ
);
CREATE INDEX IF NOT EXISTS ever_now_rail_event_pending ON ever_now_rail_event (id) WHERE acknowledged_at IS NULL;
```

Why an inbox and not "the API resolves refunds": the worker is *the only process that moves money
at a rail* (its own doc line), and `resolve_event_batch` needs `known_plugin` (auction/ranks/
activation manifests) which lives in the worker. The API writes the fact; a db-backed
`PgRailOutcomes: RailOutcomes` (`pending` = unacknowledged rows, `acknowledge` = stamp) feeds the
**existing** `rail_outcomes_once` → `resolve_event_batch` path byte-for-byte. The fake keeps its
in-memory outcomes; the worker holds a `Vec<Arc<dyn RailOutcomes>>` and drains both.

### 3.2 Plugin schema `p_payments_stripe` (`crates/plugins/payments-stripe/migrations/`, plugin
`MIGRATIONS` const, registered in `crates/api/src/plugins.rs::migration_sets()` — the guard test
`every_plugin_migration_set_is_registered` fires if forgotten once the plugin is in `build_host`)

`20260902130000_stripe_schema.sql`:

```sql
CREATE SCHEMA IF NOT EXISTS p_payments_stripe;

-- Replay guard for deliveries. One row per Stripe event id; written BEFORE any effect and locked
-- for the duration of processing.
CREATE TABLE IF NOT EXISTS p_payments_stripe.event (
    id TEXT PRIMARY KEY,                          -- evt_…
    entity TEXT NOT NULL, audience TEXT NOT NULL CHECK (audience IN ('platform','connect')),
    type TEXT NOT NULL, object_id TEXT,           -- pi_… / re_… / acct_… / cs_…
    payload_digest TEXT NOT NULL,                 -- sha256 of the raw bytes; the raw body is NOT kept
    received_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    processed_at TIMESTAMPTZ, outcome TEXT, attempts INT NOT NULL DEFAULT 0
);

-- Payer mapping: Ever Now account → this entity's Stripe customer. Replaces `payers` in config.
CREATE TABLE IF NOT EXISTS p_payments_stripe.customer (
    entity TEXT NOT NULL, account_id TEXT NOT NULL REFERENCES account(id),
    customer TEXT NOT NULL,                       -- cus_…
    default_payment_method TEXT,                  -- pm_…
    mandate_accepted_at TIMESTAMPTZ,              -- D93: off-session consent captured at first purchase
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(), updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, account_id), UNIQUE (entity, customer)
);
CREATE TABLE IF NOT EXISTS p_payments_stripe.instrument (
    entity TEXT NOT NULL, account_id TEXT NOT NULL, payment_method TEXT NOT NULL,   -- pm_…
    customer TEXT NOT NULL, brand TEXT, last4 TEXT, exp_month INT, exp_year INT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, payment_method)
);

-- Payee mapping: Ever Now account → this entity's Express account. Replaces `payees` in config (D77).
CREATE TABLE IF NOT EXISTS p_payments_stripe.payee (
    entity TEXT NOT NULL, account_id TEXT NOT NULL REFERENCES account(id),
    connected_account TEXT NOT NULL,              -- acct_…
    payouts_enabled BOOLEAN NOT NULL DEFAULT FALSE, charges_enabled BOOLEAN NOT NULL DEFAULT FALSE,
    details_submitted BOOLEAN NOT NULL DEFAULT FALSE,
    disabled_reason TEXT, requirements JSONB NOT NULL DEFAULT '{}'::jsonb,
    last_read_at TIMESTAMPTZ, created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
    PRIMARY KEY (entity, account_id), UNIQUE (entity, connected_account)
);

-- Hosted fallback: which Checkout Session belongs to which checkout, and which PI it produced.
CREATE TABLE IF NOT EXISTS p_payments_stripe.hosted_session (
    session TEXT PRIMARY KEY,                     -- cs_…
    checkout_id TEXT NOT NULL REFERENCES checkout_intent(id),
    payment_intent TEXT,                          -- learnt on checkout.session.completed
    created_at TIMESTAMPTZ NOT NULL DEFAULT now(), completed_at TIMESTAMPTZ
);
```

Referencing `account(id)` from a plugin schema is D71's named exception (plugin API may reach the
core ledger/identity) and is how `p_auction` already references nothing but strings; here the FK is
deliberate — an instrument mapped to an account that does not exist is a movement nobody owns.

`StripeConfig` keeps `payers`/`payees` **as fields** (no-removal rule) but they become
`#[deprecated]` fallbacks read only when the schema has no row, with a boot `warn!` naming the
account ids still on config. `secret_key_env` stays; two new per-entity env NAMES join it:
`publishable_key_env`, `webhook_secret_env`, `connect_webhook_secret_env`.

## 4. `POST /v1/checkout/intents` — the one entry

### 4.1 Request

```json
{ "kind": "bid",        "seller": "maria", "amount_minor": 6500, "currency": "USD",
  "email": "b@x.test", "idempotency_key": "01J…", "accept": {"tos": "2026-09-01", "privacy": "2026-09-01"} }
{ "kind": "claim",      "tag": "rust", "market": "human", "locale": "", "amount_minor": 2500, "currency": "USD",
  "email": "…", "handle": "maria", "idempotency_key": "…", "accept": {…} }
{ "kind": "activation", "email": "…", "idempotency_key": "…", "accept": {…} }
```

- `email` is **required when no session is presented** and ignored (the session's address wins)
  when one is. A presented-but-dead session is `401`, exactly as `place_bid` rules it — a person
  who believes they are signed in must not be silently demoted to a new account.
- **This route is the one money entry that accepts no credential**, by design: it is how accounts
  are born. D77's "login for every money action" is satisfied one step later —
  the *booking* always happens under an account the webhook minted, never under a guest string, so
  the worker's `account()` guard (rail.rs) is never tripped.
- `handle` is required for a signed-out **claim** (rank belongs to a seller; the seller is being
  born here). Availability is checked now (`is_claimable_handle` + `account.handle` free) and
  re-checked at booking (§5.4); there is **no reservation** — spec 009 OQ-SA-04 is unruled.
- `accept` carries the versions the page displayed; the API refuses (`422`) any version other
  than the current `LEGAL_VERSIONS` constant. The checkbox itself is enforced client-side and the
  acceptance timestamp is written at confirm (`accepted_at`, §5.4) — the API cannot see a checkbox,
  only the versions the page claims it showed.

### 4.2 Validation — "the way the engine will, without booking anything"

The engine is pure (`engine::decide_bid`, `decide_buy_now`, `RankPolicy` checks), so the quote
**calls the real decision functions** on a read snapshot and discards the effects:

| kind | reads | decides | refuses with |
|---|---|---|---|
| bid | `store::read_listing` (no lock — a quote must not serialise the auction) + `open_round` | `decide_bid`/`decide_buy_now` with `AuctionPolicy::defaults()`; a `Rejected` is the quote's `422` | `404` unknown seller; `422` `{reason}` verbatim (below floor, below D80 minimum `standing + max(5%, $5)`, closed, paused, currency) |
| claim | `p_ranks.claim` standing for `(seller, tag, locale, market, day)` | `RankPolicy`: `standing == 0 → amount ≥ entry_minor (D11/D55 $5)`, else `amount ≥ top_up_minor (D90 $5)` — two named fields, two branches, as D90 insists | `422` naming the minimum |
| activation | `account.activated_at IS NULL` for the email/session | fixed `activation_price_minor` config (D93 $5), a **separate** config row from `entry_minor`, `top_up_minor`, `slot_min_value_minor`, `increment_floor_minor` (D55/D80/D90/D93: same number, different fields) | `409` already activated |

Lane for a bid: `Lane::for_duration(listing.block)` — `≤ 8 h` hold, `> 8 h` capture (engine.rs).
The quote response says which, because the disclosure text differs ("your card is authorised" vs
"your card is charged now and refunded in full if you are outbid", D1).

### 4.3 Fee (D32, D72 §2.6)

`fee = amount.fee_at_rate(scope.policy.buyer_rate)` — `Money::fee_at_rate` rounds **up**;
`charged = amount + fee`, with the buyer rate from the month's band (D115). A rank claim carries
**no fee** (D115, amending D103): a $5 rank costs $5 (`crates/plugins/ranks/src/lib.rs`).
Activation: `fee = 0`, `charged = 500` (D93: no marketplace fee on Ever Now's own SKU). The PI amount
is `charged`.

### 4.4 The PaymentIntent (via `CheckoutRail::prepare_intent`)

| field | bid, hold lane | bid, capture lane | claim | activation |
|---|---|---|---|---|
| `amount` / `currency` | charged / USD | same | same | 500 / USD |
| `capture_method` | `manual` | `automatic` | `automatic` | `automatic` |
| `setup_future_usage` | `off_session` | `off_session` | `off_session` | `off_session` (D93: the mandate) |
| `customer` | existing `p_payments_stripe.customer` row, else a Customer created now with the email | same | same | same |
| `receipt_email` | the email | same | same | same |
| `statement_descriptor_suffix` | `EVER NOW` (D66 §4) | same | same | same |
| `payment_method_types` | `["card"]` — the launch method set (D72 §2.4, USD). Deliberately NOT `automatic_payment_methods`: a delayed-notification method can sit in `processing` for days, and under a seven-day manual hold that is a payment nobody can void, capture or book | same | same | same |
| `metadata` | `checkout_id, kind, seller, amount_minor, fee_minor, currency, idempotency_key, entity, lane` | same | `+ tag, market, locale, handle` | `kind=activation` |
| Stripe idempotency key | `IdempotencyKey::scoped(stripe, "checkout:{checkout_id}")` | | | |

`allow_redirects: "always"` is why `/pay/return` is required regardless (D83 §4): several methods
the Element can present redirect even inside an Element integration.

### 4.5 Response

```json
{ "checkout_id": "01J…", "public_token": "…", "state": "pending",
  "rail": "stripe", "mode": "test", "surface": "element",
  "client_secret": "pi_…_secret_…", "publishable_key": "pk_test_…",
  "amount_minor": 6500, "fee_minor": 325, "charged_minor": 6825, "currency": "USD",
  "lane": "hold", "minimum_next_bid_minor": 6500,
  "disclosures": {
    "version": "2026-09-01",
    "contact": "If you win, your email address is shared with maria so they can deliver the time you bought. It is used for this booking only.",
    "refusal_window": { "hours": 2, "text": "After the slot ends you have 2 hours to tell us the time was not given. Silence releases the payment to the seller." },
    "block_is_the_unit": "You are buying the whole 1-hour block. Unused time is not refunded.",
    "authorisation": "Your card is authorised for $68.25 now. You are charged only if you win; if you are outbid the authorisation is released."
  },
  "terms": { "tos": "2026-09-01", "privacy": "2026-09-01" },
  "return_url": "https://now.ever.co/pay/return?checkout=01J…&token=…" }
```

- The two disclosures the brief names — D86 (email to seller) and D79 (window length, computed
  from the block: `release_window(block)` = 2 h under 8 h, 24 h at or above) — plus the ones D89 and
  D93 attach: **no refund for unused time** (bids) and **non-refundable** (activation); claims carry
  C1's line *"a claim is a purchase of a board position, final at once"*. **All copy is
  server-authored** (like `engine::release_question`) so no surface can drift it; the web renders
  the strings verbatim.
- `publishable_key` is **served, never baked**: the web has no Stripe key in its build.
- `mode` is `test` until D81 lifts (§12); the web renders a banner from it.
- Idempotent: `idempotency_key` is UNIQUE with a `RequestFingerprint("checkout.intent", 1)` over
  `kind, seller|tag|market|locale|handle, amount, currency, email` — a replay returns the stored
  response (same `client_secret`); a different request under the same key is `409`
  (`check_replay`, key shown as `key_label`, never echoed).
- Error on the rail (`Retryable`) → `503` with `retry-after`; the row is **not** written (the PI
  was not created), so the same key retries cleanly.

### 4.6 `GET /v1/checkout/intents/{id}?token=…`

Read-only state for the sheet's poll and `/pay/return`: `{state, kind, surface, mode, domain_ref,
refusal_reason, last_failure, hosted_url?, account_created: bool, signin_link_sent: bool,
amount/fee/charged, disclosures}`. `token` must equal `public_token` (constant-time compare);
without it `404`, never `403`, so the id space cannot be probed. `no-store`.

## 5. `POST /v1/webhooks/stripe` — the authority

### 5.1 Routes and secrets

| route | Stripe endpoint type | secret env NAME | events |
|---|---|---|---|
| `POST /v1/webhooks/stripe` | "Account" (platform events) | `STRIPE_WEBHOOK_SECRET` | `payment_intent.*`, `charge.refunded`, `refund.updated`, `charge.dispute.*`, `checkout.session.completed`, `payout.*` (platform payouts are not used; recorded as `Unhandled`) |
| `POST /v1/webhooks/stripe/connect` | "Connected accounts" | `STRIPE_CONNECT_WEBHOOK_SECRET` | `account.updated`, `payout.paid` / `payout.failed` on connected accounts |
| `POST /v1/webhooks/stripe/{entity}` and `…/{entity}/connect` | a second entity (D66) | that entity's `*_env` names | same |

Two endpoints because Stripe signs account events and connected-account events with **different
secrets**; one route that tried both secrets would turn "wrong secret" into a silent success path.

**Reachability:** Stripe must be pointed at the **API origin** (`now.ever.co`), not the web proxy:
`serve.mjs::proxyToApi` whitelists request headers (`accept`, `content-type`, `x-ever-now-session`,
`authorization`) and would drop `Stripe-Signature`. As belt-and-braces the proxy forwards
`stripe-signature` **only** for `/v1/webhooks/` paths and buffers the body unchanged (it already
does), so a mis-pointed endpoint fails loudly at verification, not silently at parsing. Body cap
256 KB (Stripe events are < 64 KB); over → `413`, nothing recorded.

### 5.2 Verification — hand-rolled v1, in the plugin

`Cargo.lock` carries `async-stripe`, `-client-core`, `-connect`, `-core`, `-shared`, `-types` at
rc.8 and **no** `async-stripe-webhook`. The verifier is ~40 lines over `hmac` + `sha2` (already in
the lock, MIT/Apache) with a constant-time compare (`subtle`), in
`crates/plugins/payments-stripe/src/webhook.rs`:

```text
Stripe-Signature: t=<ts>,v1=<hex>[,v1=<hex>…]
expected = HMAC-SHA256(secret, "<ts>.<raw body>")
accept iff ANY v1 == expected (constant-time)  AND  |now − ts| ≤ 300 s
```

Why not wait for / add the rc webhook crate: D67 pins one release candidate deliberately; a second
rc crate for a 40-line algorithm is audit surface in the money path, and the parser it would give
us (typed `Event` objects) is exactly what this design **does not want** — the handlers read
`id`, `type`, `data.object.id`, `data.object.metadata`, `data.object.status` from raw JSON and
then **inspect the object at the rail** rather than trust the payload's shape. The verifier is
tested with a vector signed in-test by the same primitive (§11.1), including the multi-`v1`
rotation case and the ±300 s tolerance, with a one-byte-tamper control.

### 5.3 Phases — the same discipline as the dispatcher, for the same reason

A webhook handler has a network call in the middle (the re-read), so it is three phases, and no
transaction spans the network:

1. **Verify** (pure) → `400` on failure, nothing written. Parse `id`, `type`, object id, metadata.
2. **tx1 — record the delivery.** `INSERT INTO p_payments_stripe.event … ON CONFLICT (id) DO NOTHING
   RETURNING id`, then `SELECT … FOR UPDATE NOWAIT` on the row:
   - inserted, or existing with `processed_at IS NULL` → proceed (attempts + 1), commit tx1;
   - existing with `processed_at IS NOT NULL` → `200 {replay: true}` (Stripe re-delivered);
   - lock refused (`NOWAIT`) → another delivery is mid-flight → `409` so Stripe retries later and
     the in-flight one's answer stands (never two handlers on one event).
3. **Network — inspect.** `CheckoutRail::inspect(entity, pi)` (or `payee_standing` for
   `account.updated`; refunds go straight to the inbox). The event is *a hint to go and look*
   (contract doc); the rail's current answer is what the handler acts on, which is also what makes
   out-of-order delivery harmless (§5.6).
4. **tx2 — act, atomically.** Lock the `checkout_intent` row (`FOR UPDATE`), lock the event row,
   run the state machine (§5.4), mint/persist/book, mark `processed_at` + `outcome`, commit.
   Failure → rollback → `500` → Stripe retries → step 2 finds the unprocessed row and runs again.
   Crash between 2 and 4 → identical. Two **different** events for one PI → serialised on the
   checkout row lock, decided by its state (§5.4), and the domain is guarded twice more by
   `p_auction.bid_claim` / `p_ranks.claim_key` (the checkout's `idempotency_key` **is** the bid's)
   and by `ledger_idempotency` (repo rule 2.2). Three guards, none of them a balance.

Outcomes: `processed`, `replayed`, `ignored:<why>` (an event for an object not ours — `200`, we
must not 5xx forever on somebody else's test traffic), `refused:<reason>`, `parked:<reason>`
(unmappable inspect status → `200`, row parked for a human, warn).

### 5.4 Handlers

**`payment_intent.amount_capturable_updated`** → `HoldPlaced` (bid, hold lane):

1. `inspect` must say `Held` with `amount == charged`, else `ignored`/`parked`.
2. Checkout `pending` → else replay-safe no-op (`booked` already) or `ignored` (`expired`).
3. **Account**: `checkout.account_id` if set (signed-in checkout) else
   `find_or_create_account(inspected.payer_contact ?? checkout.buyer_email)`. Created → also
   `issue_login(tx, email, "{web}/login/verify")` so the person has a way in
   (`mail_outbox` row in the same tx; `signin_link_sent = true`).
4. **Instrument**: upsert `p_payments_stripe.customer (entity, account) ← (customer, pm)` and
   `instrument`; `mandate_accepted_at = now` (the PI carried `setup_future_usage=off_session` and
   the buyer accepted the terms — D93's mandate, recorded at first purchase).
5. **Book**: `service::place_bid(tx, seller, BidRequest { bidder: account.id, amount,
   idempotency_key: checkout.idempotency_key, rail_hold: Some(pi) }, now, policy)` — the **same
   engine path** as `POST /v1/sellers/{s}/bids`. `BidRequest` gains `rail_hold: Option<String>`;
   `engine::bid_money_effects` puts it on `Hold { rail_hold }` (hold lane) and
   `decide_buy_now` puts it on `Capture { hold_id: None, rail_ref }` (buy-now). Then
   `ever_now_plugin_host::apply(tx, AUCTION, …, &placed.effects)` — ledger `money.hold` +
   `money.rail` job, exactly as today.
   - `Leading` / `Won` → `state = booked`, `domain_ref = auction id | slot id`,
     `accepted_at = now`, `account.tos_version/tos_accepted_at`.
   - `Rejected {reason}` (outbid meanwhile, closed, below increment) → `state = refused`,
     `refusal_reason`, and enqueue `checkout.void {checkout_id, pi}` (§7.3) — the hold is released
     **by the worker through the rail**, never by the API in the handler.
   - replay (same key, same fingerprint) → stored response, `Effects::none()`, `booked` stands.

**`payment_intent.succeeded`** → `CaptureSucceeded`:

- **claim**: mint account as above; if `checkout.handle` and the account has none →
  `claim_handle(tx, account, handle)`; taken meanwhile → `refused` + `refuse_prepaid` (below).
  Then `place_claim(tx, ClaimRequest { seller: account.handle, …, idempotency_key,
  rail_ref: Some(pi) }, now, policy)` — `claim_effects` emits `Capture { hold_id: None, rail_ref }`
  + `Settle` (unchanged); `apply` books both and the worker's capture **adopts** the succeeded PI.
- **activation**: mint account; `account.activated_at = now`; `activation::activate(…)` →
  `Capture { rail_ref: pi }` + `SettlePlatform { purpose: "activation" }`; `booked`.
- **bid, capture lane** (week/month, D1): as HoldPlaced but the engine emits `Capture { hold_id:
  None, rail_ref }` (`Lane::Capture`) and refunds the displaced leader as today.
- **bid, hold lane**: this event arrives **after our own capture** (auction close). The checkout
  is already `booked`; the handler records `outcome = confirmed-capture` and nothing else — the
  ledger already says `money.captured` from the worker's answer.
- A `Rejected` on a **captured** PI (capture-lane bid / claim refused): the money DID move at the
  rail and the books must say so — `service::refuse_prepaid(tx, kind, request, reason)` (new, in
  the auction and ranks plugins) emits `Capture { rail_ref: pi }` (adopt) **and**
  `Refund { capture_id, payer, amount: charged, key: "…:refuse-refund" }` in one apply;
  `state = refunding`; `RefundSettled` later → `refunded` (§5.5).

**`payment_intent.payment_failed`** → `PaymentFailed`: `last_failure = decline code` (opaque text,
never logic), state stays `pending` — the Element lets the buyer retry another card on the same
PI. **No account is minted on a failed payment** (D83 §3: the authority is the successful charge);
§11 holds this as an absence with the success path as its control.

**`payment_intent.canceled`** → `Cancelled`: `pending → canceled` (Stripe expired it, or our
`checkout.void`/`sweep` cancelled it). `refused/voiding → voided`. Anything else → `ignored`.

**`checkout.session.completed`** (hosted fallback, §9): learn `payment_intent` from the session,
set `checkout_intent.rail_ref = pi`, `hosted_session.payment_intent`, then continue as the PI
handlers above using the inspected PI status (so a `HoldPlaced`/`CaptureSucceeded` that arrived
*before* this event, and was `ignored` because no checkout matched the PI, is re-derived here
from the inspect — order-independent).

**`charge.refunded`**, **`refund.updated`** → `Refund(RailEventKind::{RefundSettled |
RefundFailed{reason}})` keyed on the **refund id** (`re_…`): write `ever_now_rail_event`
(`source_event = "stripe:{evt}"`, `reference = re_…`). The worker's `resolve_one` finds the
movement by `(rail, rail_ref)` in `ever_now_rail_call`, claims the terminal resolution
(`claim_resolution`, one winner), posts `RefundSettled`/`RefundFailed` as the originating plugin —
the existing path, unchanged. The API also flips `checkout_intent.refunding → refunded` **only**
when the worker acknowledges (a `checkout.refund-settled` outcome the worker writes), never from
the webhook alone — the ledger fact comes first.

**`charge.dispute.created` / `closed`** → `Dispute(...)` → inbox row. `resolution_command` returns
`None` for disputes today ("a dispute is a product decision"); the row sits unacknowledged and is
counted by the parked-jobs observer — visible, not handled (D72 §2.2; the staff surface is not built).

**`account.updated`** (connect route) → `PayeeUpdated`: `payee_standing` re-read →
`p_payments_stripe.payee` upsert (`payouts_enabled`, `details_submitted`, `disabled_reason`,
`requirements`, `last_read_at`); no money.

Every other type → `Unhandled(type)` → `200`, `outcome = ignored:unhandled`.

### 5.5 `checkout_intent` state machine

```text
pending ──HoldPlaced|CaptureSucceeded, engine accepts──▶ booked            (terminal for the checkout)
pending ──PaymentFailed────────────────────────────────▶ pending (last_failure set; buyer retries)
pending ──Cancelled (Stripe) | checkout.sweep (24 h)───▶ canceled | expired
pending ──POST /v1/checkout/sessions──▶ superseding ──void ok──▶ pending (surface=hosted, rail_ref=cs_…)
                                                  └─void refused (already paid)──▶ pending, 409
pending ──HoldPlaced, engine REFUSES───────────────────▶ refused ──checkout.void ok──▶ voiding ──Cancelled──▶ voided
pending ──CaptureSucceeded, engine REFUSES─────────────▶ refunding ──RefundSettled──▶ refunded
                                                                  └─RefundFailed───▶ refunding + parked (human)
```

`booked` is terminal for the **checkout**; the bid's own life (`p_auction.round/slot`) continues
under the existing engine. Nothing ever moves a checkout backwards, and no transition is driven by
a browser.

**Money is never dropped, whatever state the checkout is in.** Any *captured* payment carrying our
`metadata.checkout_id` that is not the payment the checkout booked is **adopted and refunded in
full**; any *held* payment on a checkout that is not booked gets a `checkout.void` job. `ignored`
is reserved for objects that have no checkout at all. Three real paths reach that rule — a payment
that succeeds after the sweep expired the checkout, a fallback whose Element confirm won the race
against the void, and a hold on a checkout the sweep already voided — and each is money at the
rail that must go on the books one way or the other (Constitution III).

### 5.6 Replay, duplicates, ordering — stated as the four cases

| case | what happens |
|---|---|
| same event id twice | event row exists + processed → `200 replay`; in flight → `409`, Stripe retries |
| two distinct events, one PI, concurrent | both pass step 2; tx2 serialises on the checkout row; second sees `booked`, records `outcome = already-booked`; bid_claim + ledger_idempotency would refuse a double booking even if the state check were removed (§11 has that control) |
| `canceled` before `amount_capturable_updated` | `pending → canceled`; the late HoldPlaced inspects the PI, Stripe says `Cancelled` → `ignored:not-held`; **no** bid |
| our capture's `succeeded` arrives before Stripe's | impossible to matter: the worker recorded the capture from its own answer; the event confirms and writes nothing |

### 5.7 Raw payloads

Only a `payload_digest` and the fields the handler used are kept (spec 010 OQ-PR-04 default).
The `ever_now_rail_event.raw` column holds the **object** JSON for refund/dispute facts (the audit
trail the contract's `RailEvent.raw` exists for); PI payloads are not retained — the PI is
re-readable at the rail for the life of the account.

## 6. Instrument persistence and the Hold decision

### 6.1 The decision: **`Hold` carries the rail reference; `authorize()` ADOPTS**

Rejected alternative: "the webhook posts the Hold as already-authorised" — a new
`MoneyCommand::HoldConfirmed` (rejected; it does not exist and must not be built) that books `money.hold` and writes `ever_now_rail_call` as
`succeeded` from inside `apply()`, with no job and no rail call.

Chosen: `Hold { rail_hold: Some(pi) }` → `apply()` books `money.hold` and enqueues `money.rail`
exactly as today → the worker's phase 1 writes the `ever_now_rail_call` row `in_flight` and commits →
phase 2 calls `StripeRail::authorize(AuthorizeRequest { existing_hold: Some(pi), … })`, which
**retrieves** the PI (expanding `latest_charge`) and verifies `status == requires_capture`,
`amount == request.amount.minor()`, currency, `capture_method == manual`; returns
`RailHold { reference: pi, amount, expires_at: latest_charge.payment_method_details.card
.capture_before /* finally populated */, instrument: pm, payer_contact }` → phase 3 records
`succeeded` with `rail_ref = pi`.

Justification against the dispatcher's phases and exact-compensation semantics:

1. **One bookkeeping mechanism.** The rail-dispatch migration's own rule: *"a second bookkeeping
   mechanism is a second thing that can disagree with the first."* `HoldConfirmed` would make
   `apply()` a second writer of `ever_now_rail_call`, and every later `Capture`/`ReleaseHold`
   prerequisite lookup (`rail.rs::prerequisite` → `movement_key("money.hold", "auction:bid:{k}:hold")`
   → `rail_ref`) would depend on both writers agreeing on the key format. Adopting keeps exactly one
   writer and zero new join paths.
2. **Compensation stays exact and stays meaningful.** If, between the webhook and the worker,
   Stripe cancels the PI (issuer reversal, fraud block, the 7-day authorisation limit on a slow
   queue), `authorize` returns `Permanent("hold no longer capturable: canceled")`;
   `record_failure` reverses the optimistic `money.hold` entry (`money.hold_reversed`) **in the same
   transaction** that records the terminal answer and parks the job with the reason. The books go
   back to zero by the existing mechanism. With a fact-posted hold there is no optimistic entry —
   and also no mechanism that notices the PI died until the capture at close fails, by which time
   the round has already named a winner.
3. **It is the missing read-back.** `resolve_events`'s doc admits the honest next step is
   `inspect`. The adopt path is that read-back at the one place it matters most: the ledger's
   `money.hold` is *confirmed against the rail* before the movement is marked `succeeded`.
4. **Nothing else learns a variant.** `rail_op()`'s exhaustive match, `known_plugin`,
   `compensate_terminal_failure`, the job payload shape, `by_rail_ref` — all unchanged. The
   webhook path and the (future) off-session path produce the **same** `money.hold` row and
   the same `ever_now_rail_call` row; only `existing_hold` differs.

Cost: one extra GET per bid at the worker. A bid is a human act; the GET is idempotent and ~100 ms.

The same rule for `Capture { rail_ref }`: `StripeRail::capture(existing: Some(pi))` retrieves;
`requires_capture` → `POST /capture` (amount_to_capture = amount); `succeeded` → adopt (verify
amount) and return `latest_charge` as the `RailCapture` reference (refunds and
`source_transaction` transfers run against the charge, as today); anything else → `Permanent`.
Idempotency key for the capture call is still the entry ULID (`IdempotencyKey::scoped(rail,
entry_ulid)`), so a retried job re-sends the identical request.

`release()` is unchanged — the outbid leader's `ReleaseHold { hold_id }` resolves the PI through
`ever_now_rail_call` as today and cancels it; already-cancelled is success.

### 6.2 Who resolves an account to a rail object

The contract's rule stands: `PayerRef.instrument` / `PayeeRef.position` are resolved by the
**caller** and handed to the rail opaque. The worker's `payer_ref`/`payee_ref` (rail.rs) — in
phase 1, inside the transaction — call the Stripe plugin's **store** functions
(`ever_now_plugin_payments_stripe::store::{default_instrument, payee_position}(conn, entity,
account_id) -> Option<RailRef>`), compiled in under the `stripe` feature (§7.1), T5 → T4, allowed.
With the fake rail they stay `None` (the fake ignores both). The rail itself never holds a pool;
the plugin owns its schema *and* the queries over it, the composition root merely invokes them —
"the rail maps them to whatever it needs in its own schema".

`Transfer.payee` is the seller **handle** (the ledger's `seller:{handle}`), while the rail wants an
`AccountId`: `payee_ref` resolves `account.handle = payee → id` (the worker gains a `ever-now-auth`
dependency, T5 → T2) and then `payee_position`. A handle with no `payee` row → `Permanent("no
receiving position on file")` → the transfer job parks with that reason (it means the seller has
not finished Express onboarding), and `GET /v1/my/payouts` shows exactly that.

## 7. Wiring `StripeRail`

### 7.1 Feature, not bare dependency — but on by default

`ever-now-api` and `ever-now-worker` gain `ever-now-plugin-payments-stripe = { workspace = true,
optional = true }` behind `[features] stripe = ["dep:ever-now-plugin-payments-stripe"]`,
`default = ["stripe"]`. Downward edges only (`check-crate-tiers.mjs` passes; no plugin sibling).
Why a feature and not a plain dep: D21's standing test ("delete a plugin and the product still
builds") and the self-host demo, which must be able to ship a binary that physically cannot reach a
real rail. Why default-on: the deployed image must not need a special flag to contain the one live
rail.

`build_rail_for(configured, demo_mode)` in worker `main.rs` gains

```rust
#[cfg(feature = "stripe")]
(Some("stripe"), _) => { let plugin = StripePaymentsPlugin::new(); plugin.configure(&stripe_config()?)?;
                         plugin.init(&cx).await?; let rail = plugin.rail()…;
                         Ok(RailContext { rail, outcomes: vec![Arc::new(PgRailOutcomes::new(pool))] }) }
```

and the existing refusal keeps `unknown` as its control. The test
`a_provider_not_compiled_into_this_worker_refuses_to_boot` becomes `#[cfg(not(feature = "stripe"))]`
for `"stripe"` and stays unconditional for `"unknown"`. Fake + demo is byte-for-byte as it is.

The **API** builds the same plugin in `plugins::build_host()` under the feature (so its migrations
join `migration_sets()` and the guard test covers them) and exposes `Arc<dyn CheckoutRail>` on
`AppState` (`checkout: Option<Arc<dyn CheckoutRail>>`; `None` under the fake outside demo mode →
`POST /v1/checkout/intents` answers `503 "no checkout rail"`). The pin in `main.rs` — scope rail ==
built rail — is kept and extended to the API.

### 7.2 Configuration

`StripeConfig` comes from `EVER_NOW_PAYMENTS_STRIPE_CONFIG` (inline JSON or a path) when set —
multi-entity, D66 — and otherwise is **synthesised** for `EVER_NOW_PLATFORM_ENTITY`:

```json
{ "default_entity": "<entity>",
  "entities": { "<entity>": {
      "secret_key_env": "STRIPE_SECRET_KEY", "publishable_key_env": "STRIPE_PUBLISHABLE_KEY",
      "webhook_secret_env": "STRIPE_WEBHOOK_SECRET", "connect_webhook_secret_env": "STRIPE_CONNECT_WEBHOOK_SECRET",
      "statement_descriptor": "EVER NOW", "live_allowed": false } } }
```

Config still carries env **names**, never values; a pasted `sk_` is refused unechoed (existing
test). `live_allowed` defaults false (§12).

### 7.3 Worker jobs — the loop, closed

| job | trigger | what it does | ruling |
|---|---|---|---|
| `money.rail` (existing) | `apply()` | authorize = adopt the checkout's PI; capture = capture-or-adopt; release = cancel; refund; transfer; payout | D30 |
| `auction.close` (existing) | scheduled close | `Capture { hold_id: leader.money_ref }` → PI capture (**capture on win**); `Settle` or escrow | D25 |
| outbid (existing, in `place_bid`) | new leader | `ReleaseHold` → PI cancel (**release on outbid**) | D1 |
| refusal → refund (**NOT in force** — `engine::REFUSAL_REFUND_IS_AUTOMATIC` is `false`; the window is enforced at both ends; the refund is not built) | `POST /v1/slots/{id}/dispute` inside `release_window` (D79) | the held branch `bb030a0`'s state machine: `pending → refunded`, `Refund { capture_id, payer, amount: charged }` (**full charge incl. buyer fee**, D76); the worker calls `refund`; `RefundSettled` via the inbox; copy says *"we have started your refund"* until then | D76, D78 (free, counted: `p_auction.slot.disputed_at` is the count's source), D79 |
| `escrow.release` (existing) | confirm / silence | `Settle`, then **enqueue `payout.transfer` at `release_at + guard_hours(tier)`** — measured from **window close**, not slot end | D92 |
| `payout.transfer` (new) | scheduled | `service::transfer_due(conn, slot_id, payee_account_id)` → `Transfer { payee: handle, amount: seller_net (bid − 10%, `split_rate`), source_capture: capture_ref, key: "transfer:{slot_id}" }` → `transfer` with `source_transaction = ch_…` to the Express account; no `payee` row → parks with the reason | D77, D91, D92; `guard_hours`: tier 0 = 72 h **config** (`payout_guard_hours: [72, 24, 0]`, inside D91's 48–72) |
| `checkout.void` (**built**, `crates/checkout/src/voids.rs`) | engine refused a hold-lane checkout, or a stray hold was found on one | reads the payment back, then acts on what the RAIL says: `Held` → **`PaymentRail::release`** (not `void` — `void` refuses a held payment by contract, so the obvious call answers "released" while the money stays on the card); `AwaitingPayer`/`Failed` → `void`; `Cancelled` → already done; `Captured` → hand to `booking::book`, which adopts and refunds it; `Processing` → retry. Then `refused`/`voiding → voided` | — |
| the sweep (**built** as a paced pass in the money loop, `worker::sweep_pass` every `SWEEP_INTERVAL` = 60 s — a job kind would have needed a scheduler to schedule the scheduler) | the worker's own clock | **inspects every open checkout at the rail and acts by status** — `Held`/`Captured` → run the booking (this IS spec 010 FR-017's pull reconciler), `Processing` → wait, `AwaitingPayer` older than 24 h → void + `expired`, stale `superseding` → revert to `pending`. It never voids blind: "pending for 24 h" is not a status, and a pending row whose payment is HELD is a buyer who saw "authorised" and is waiting | — |

`known_plugin` (rail.rs) gains `activation`. `Payout` (instant / scheduled) is **not** scheduled by
anything here (§14) — Express accounts pay out on Stripe's schedule
(`settings.payouts.schedule.interval = "weekly"` at account creation, the free batched default of
D55; a seller preference later).

Under D92 the top tier's guard is `guard_hours(2) = 0`: no guard after window close.

## 8. Connect Express (D77)

- **`POST /v1/my/payouts/onboard`** (session + handle required; `401`/`409` as `/v1/my/wallet`):
  if no `p_payments_stripe.payee` row for `(entity, account)` → `onboard_payee` creates an
  **Express** account (`type=express`, `email`, `capabilities.card_payments.requested=true` and
  `capabilities.transfers.requested=true` — Stripe refuses `transfers` alone for some countries,
  the US among them; see `express_capabilities` in `crates/plugins/payments-stripe/src/checkout.rs`,
  `business_profile.url = https://now.ever.co/{handle}`, `metadata {account_id, entity}`,
  `settings.payouts.schedule.interval = weekly`) with idempotency key `"payee:{entity}:{account}"`,
  inserts the row; then an **Account Link** (`type=account_onboarding`,
  `return_url = {web}/dashboard/payouts?return=1`, `refresh_url = {web}/dashboard/payouts?refresh=1`)
  → `{ url, expires_at }`. Links expire in minutes and are single-use, so this is called each time
  the seller clicks "Set up payouts"; the account is created once.
- **`GET /v1/my/payouts`** → `{ state: none|onboarding|restricted|enabled, payouts_enabled,
  details_submitted, requirements_due: [..], disabled_reason, tier, guard_hours, next_transfer_at?
  }` from the `payee` row; when `state != enabled` and `last_read_at` is older than 1 min the
  handler re-reads `payee_standing` (cheap GET, given up after 3 s for the stored row, with no
  database connection held meanwhile) so a seller returning from Stripe sees the truth
  even if the `account.updated` webhook is late. **The `account.updated` webhook is the primary
  updater**; the re-read is the honest fallback, never the only path.
- **A workspace's own payee** (spec 034 FR-027) is onboarded through the same link, which returns its owner to
  `{web}/dashboard/workspace?w={workspace}` with the same `return=1` or `refresh=1`: an owner may hold no handle, and
  the seller's payouts page has nothing to show them. `GET /v1/seller-workspace/payees` re-reads it the same way.
- Web: `/dashboard/payouts` (hydrating page) with the state, the button, and the D2 copy: Stripe
  holds the seller's money; Ever Now renders it. No bank data ever touches Ever Now.
- Tier 0 for everyone at launch (`p_wallet.seller.tier` default 0). D91(a)'s Ever Now-funded Identity
  check after the first **settled** sale, and (b)'s automatic tier-2 promotion, are left out (§14)
  — the seam is `wallet::store::set_tier`, which exists. A later ruling amends (a): the check is
  **opt-in and seller-paid**; its design is
  `specs/026-identity-verification/`.

## 9. Hosted Checkout fallback and `/pay/return` (D83)

### 9.1 The mechanism, stated exactly

Stripe Checkout **cannot be pointed at an existing PaymentIntent** (a Session creates its own).
So "the same PaymentIntent" is achieved by **replacement under one checkout**: the Element's PI is
**cancelled** (idempotent `void`) and the Session's PI takes its place on the same
`checkout_intent` row, with the same `idempotency_key`, `metadata.checkout_id` and disclosures.
Convergence = one checkout row, one domain booking, one ledger entry, whichever object paid — and
the webhook handlers look up the checkout by `metadata.checkout_id` first, then by `rail_ref`,
so a PI event from the Session resolves to the same row.

`POST /v1/checkout/sessions { checkout_id, token }`:

1. `token == public_token`, `state == pending`, `surface == element` else `409`.
2. `inspect(pi)`: `Held | Captured | Processing` → `409 already-paid` (nothing to fall back to;
   the sheet's poll will show it). `AwaitingPayer | Failed` → continue.
3. `void(pi)` (network, no tx open), then `prepare_hosted { mode: payment, line_items: [{
   price_data: { currency, unit_amount: charged, product_data: { name: "<kind label>" } } }],
   customer, customer_email, payment_intent_data: { capture_method, setup_future_usage:
   off_session, metadata (same), receipt_email, statement_descriptor_suffix }, client_reference_id:
   checkout_id, success_url: "{web}/pay/return?checkout={id}&token={t}&session={CHECKOUT_SESSION_ID}",
   cancel_url: "{web}/pay/return?checkout={id}&token={t}&cancelled=1", expires_at: now + 30 min,
   idempotency: "cs:{checkout_id}" }`.
4. tx: `surface = hosted`, `rail_ref = cs_…`, `hosted_session` row → `{ url }`. A confirm that
   raced the void fails at Stripe with "intent canceled"; the sheet reads the state and says
   *"this checkout moved to Stripe's page"*.

### 9.2 Defined triggers (D83 §2 — "an undefined trigger is untestable")

| trigger | detection in `checkout.js` | exercised by |
|---|---|---|
| Element load failure | `Stripe.js` script `onerror`, or `elements.create('payment')` not `ready` within 8 s, or `loaderror` event | Playwright `page.route('https://js.stripe.com/**', abort)` |
| unsupported method | `confirmPayment` error with `type == 'validation_error'`/`code` in `{payment_method_unsupported, payment_intent_unexpected_state, intent_unsupported}` and the PI still `AwaitingPayer` | unit test with a stubbed `window.Stripe` |
| explicit recovery link | `[data-checkout-hosted]` "Having trouble? Pay on Stripe's page", shown while `pending` | Playwright click |

### 9.3 `/pay/return`

`apps/web/src/routes/pay/return.tsx` — **runtime-free** (§10.4), server-renders the shell and
loads `checkout.js`, which polls `GET /v1/checkout/intents/{id}?token=` every 2 s for 60 s. Query
params Stripe appends (`payment_intent`, `payment_intent_client_secret`, `redirect_status`,
`session_id`) are **read only to pick the message shape**, never to set state: `redirect_status=
succeeded` renders *"Payment authorised — placing your bid…"* until the server says `booked`.
Messages by state: `pending` *"waiting for your bank"*; `booked` *"Bid placed / You won this slot
{range} / Rank claimed / Account activated"* (+ *"we emailed a sign-in link to {email}"* when
`account_created`); `refused` *"Not accepted: {reason}. The authorisation on your card is being
released."*; `voided` *"…has been released."*; `refunding` *"we have started your refund"*;
`refunded` *"refunded"*; `canceled|expired` *"this checkout ended; nothing was charged"* (true:
only a `Held`/`Captured` PI can book). After 60 s: *"still waiting — we will email you"*.

## 10. Web

### 10.1 Surfaces

| page | route | runtime | mounts checkout for |
|---|---|---|---|
| bid sheet | `/@{handle}` (`[handle].tsx` → `market/view.ts`) | free | `bid` |
| claim | `/claim?tag=&amount=&market=` (new; the home widget's GET form and the dashboard's "Pay and claim" point here in element mode) | free | `claim` |
| activation | `/activate` (new; D93 — its own URL, never a board listing) | free | `activation` |
| return | `/pay/return` (new) | free | polling only |
| payouts | `/dashboard/payouts` (new) | hydrates | — (no card entry) |

The dashboard's existing claim form is kept as the **direct**-mode form (fake rail / demo); in
element mode it renders with `action="/claim"` (GET prefill). One checkout page shape, one CSP.

### 10.2 Two modes, decided by the server

`market_state` / the claim quote / `/activate` render `data-checkout="element"` when a rail is
installed and `data-checkout="direct"` otherwise (fake + demo). The web is a separate process, so
it asks the API: `GET /v1/checkout/terms` reports `checkout` (a rail is installed) and `required`
(the direct lanes answer `402`). An environment variable on the web would be a second source of
truth for a question only the API can answer. The web caches the answer for 30 s per process,
falls back to `direct` when the API has *never* answered, and keeps the *last known* answer when a
later read fails: a blip must not flip live payment pages into a mode whose purchase control is
refused.
Direct mode is **today's behaviour, byte for byte** (market.js POSTs `/v1/sellers/{s}/bids`; the
fake authorises) so every existing e2e keeps holding. Element mode hands off:
`market.js` submit → `window.__everNowCheckout.start({kind:"bid", seller, amount_minor, currency,
idempotency_key: pendingKey})` (≈150 B added to market.js; live.js untouched).

Under `EVER_NOW_RAIL=stripe` the direct endpoints (`POST /v1/sellers/{s}/bids`, `POST
/v1/tags/{slug}/claims`) answer **`402 {checkout: "/v1/checkout/intents"}`** for a caller with no
off-session mandate — which at launch is everyone (D83 §5 is out of scope, §14). A browser
never books a Hold that the worker would have to authorise off-session against a saved card.

### 10.3 `checkout.js` — its own file, its own budget

`apps/web/src/live/checkout.js` → `public/checkout.js` via `tools/build-checkout.mjs`, budget
**6 KB gzipped** (assumed pending a spec, enforced like `build-market.mjs`; over fails the build).
Loaded `defer` **only** on the four pages above. It: loads `https://js.stripe.com/v3/` on first
`start()` (never on page load — Lighthouse), calls `/v1/checkout/intents` with the sheet's key,
renders the fee breakdown + server-authored disclosures + ToS/Privacy checkbox (`required`;
`data-tos-version`), mounts `elements.create('payment', {layout: 'tabs'})` into
`[data-payment-element]`, shows the email field when `data-signed-in` is absent, and on submit
calls `confirmPayment({ elements, confirmParams: { return_url, receipt_email }, redirect:
'if_required' })`. States are written into nodes that already exist (`[data-checkout-status]`,
`[data-checkout-mode]` test banner), nothing reflows.

Honest states, same discipline as the bid form's:

- intents call fails / 5xx → *"We don't know whether the checkout was created — retrying is safe:
  it re-asks with the same key."* (the key survives; the server replays)
- `confirmPayment` error → `error.message` verbatim (Stripe writes them for people); same PI.
- success → *"Authorised — placing your bid…"* then poll (`GET …/intents/{id}`) until
  `booked|refused`; never *"bid placed"* from the client's own success callback.
- network loss mid-poll → *"We don't know yet — check your email or refresh."*

### 10.4 PCI 6.4.3 / 11.6.1 — the documented obligations (D83 §1)

- **Script inventory** (`docs/security/payment-page-scripts.md`, new): the payment pages load
  exactly three scripts — `/market.js` and `/checkout.js` (first-party, built and hashed by
  `build-*.mjs`, the hashes written to `public/scripts.manifest.json`) and `https://js.stripe.com/v3/`
  (Stripe; SRI is not offered by Stripe — recorded as the one un-pinned script and the reason the
  CSP pins its host). `/live.js` is **not** loaded on payment pages (they are not boards).
- **CSP** on the payment routes, set by `serve.mjs` (`paymentPolicy`): `frame-ancestors 'none';
  base-uri 'none'; object-src 'none'; script-src 'self' 'nonce-…' https://js.stripe.com; frame-src
  https://js.stripe.com https://hooks.stripe.com; form-action 'self' https://checkout.stripe.com`.
  It is additive (no `default-src`), so it only narrows directives that would otherwise be unset.
- **A per-request nonce** (`apps/web/src/csp.ts`), minted in `serve.mjs`, placed in that response's
  own policy and forwarded on a request header set last so a client cannot supply its own. Being
  runtime-free removes the *framework's* inline scripts, not the document's: the theme script in
  `entry-server.tsx` (which must run before first paint) and the seller page's
  `application/ld+json` block, which a browser evaluates against `script-src` like any other inline
  script. Without the nonce a strict `script-src` would block both — a dark theme flashing white
  and structured data that never parses. A hash breaks silently on the first whitespace edit.
- **`connect-src` and `img-src` are deliberately not set.** Stripe.js talks to more hosts than its
  documentation lists, and a wrong enumeration does not degrade — it stops the card box loading,
  invisibly, until a buyer meets it. The inventory in `docs/security/payment-page-scripts.md`
  records that as the open item.
- **Tamper detection** beyond the CSP — a check that fetches the payment pages and compares their
  scripts and hashes with the inventory — is not built.

The SAQ level is **not asserted** here — D83 says it is confirmed with Stripe and the acquirer.

### 10.5 Session after payment

The magic link issued in §5.4 step 3 is the only login (D12). `/pay/return` says so. A signed-in
checkout (cookie present → `x-ever-now-session` forwarded by the proxy) carries `account_id` from the
start and needs no link.

## 11. Tests — every absence with its control

### 11.1 Rust, no network

| test | file | claim | control |
|---|---|---|---|
| verifier accepts a payload signed in-test with the same HMAC | `payments-stripe/src/webhook.rs` | v1 verify | one byte flipped → reject; `t` 301 s old → reject; second `v1=` (rotation) accepted |
| `classify`/`map_error` unchanged; new `Inspected` mapping table | `rail.rs` | every PI status maps or lands in `Failed{unmapped}` | an invented status string → `unmapped`, never `Held` |
| `MoneyCommand` serde: old payload without `rail_hold`/`rail_ref` parses | `core/src/ports.rs` | `#[serde(default)]` | payload **with** the field round-trips |
| `SettlePlatform` mapping balances, posts to `revenue:ever_now:activation`, `rail_op` is `NoneBecause` | `plugin-host/src/apply.rs` | | `Settle` with fee 0 is refused (the reason the new variant exists) |
| fee: `$60.03` bid → fee `301`, charged `6304` in the intents response | `api/tests/checkout.rs` | D72 §2.6 up | `$60.00` → `300` (no phantom cent) |
| bid below `standing + max(5%, $5)` → `422` naming the minimum; `$100 → $105` boundary | same | D80 | `$105` on `$100` standing → `200` |
| claim `standing == 0` below `entry_minor` → `422`; `standing > 0` below `top_up_minor` → `422` **with the two fields set to different values** | same | D90's blind spot | each branch reads its own field |
| signed-out intent without `email` → `422`; dead session → `401` | same | | signed-in without email → `200` |
| replay of `POST /v1/checkout/intents` returns the same `client_secret`; changed amount → `409` | same | FR-4 | |
| `publishable_key` present in the response; absent from every built web asset (`grep` over `dist/`) | `apps/web` test | §12 "never baked" | inject a fake key into a fixture asset → the grep finds it |

### 11.2 Rust, real Postgres, fake rail (`crates/integration-tests/tests/checkout_flow.rs`)

| test | claim | control |
|---|---|---|
| webhook `HoldPlaced` → account minted, `customer`+`instrument` rows, `bid_claim`, `money.hold` with `rail_hold`, `money.rail` job; `run_one` → `authorize` **adopted** (`ever_now_rail_call.rail_ref == pi`, fake created **no second hold**) | payment creates the account; adopt | the fake's hold count before/after; a different email has no account row |
| same event id twice → one of everything | replay | two *different* event ids for one PI → one of everything (the state guard); and with the state guard patched out in the test, `bid_claim` still refuses the second (repo rule 2.2 control) |
| `payment_failed` mints **no** account | D83 §3 | `succeeded` for the same email mints one |
| `canceled` then late `HoldPlaced` → `ignored`, no bid | ordering | the reverse order books |
| engine refuses (outbid between quote and confirm) → `refused`, `checkout.void` job, worker voids, `voided` | release on refusal | a not-outbid checkout books |
| capture lane: `CaptureSucceeded` + refusal → `Capture(adopt)` + `Refund` booked, worker refunds, inbox `RefundSettled` → `resolve_event_batch` posts it once, `refunded` | prepaid refusal | duplicate inbox row → `Replay`, no second discharge |
| win: `auction.close` → `Capture{hold_id}` → fake captures the adopted hold; outbid: `ReleaseHold` → fake cancels it | capture on win / release on outbid | balances on `holds:pending:{buyer}` are zero afterwards |
| refusal inside the window → `Refund` of the **full charge incl. fee** → `refund_committed`; after the window → `409`, nothing booked | D76/D79 | |
| release → `Settle` + `payout.transfer` scheduled at `release_at + 72 h`; run it early → no-op; at time → `Transfer` with `source_capture = ch_…`, `payee_position` resolved; no `payee` row → parked with "no receiving position" | D92 timing, D77 | tier set to 2 → scheduled at `release_at + 0` |
| **capture racing a release**: two workers, one hold, `run_one` on the close's `Capture` and an outbid's `ReleaseHold` concurrently → exactly one of `{captured, released}` at the fake; the loser parks and compensates; balances net to one state | concurrency | sequential order produces the same end state |
| `activation`: `Capture(adopt)` + `SettlePlatform`, `account.activated_at`, `mandate_accepted_at`; second activation → `409` | D93 | |
| `PgRailOutcomes` presents unacknowledged rows and hides acknowledged ones | inbox | |

### 11.3 Rust, real Stripe TEST mode (`payments-stripe/tests/stripe_test_mode.rs`, gated on
`STRIPE_SECRET_TEST_KEY`, live keys refused)

The skip is loud **and can be made fatal**: `EVER_NOW_REQUIRE_STRIPE=1` turns a missing key into a
refusal to pass. It has to be, because libtest swallows a passing test's stderr — five skipped
tests printed nothing and were byte-identical to five real ones inside `tools/preflight.sh`, the
gate that exists to catch exactly that. The CI job that holds the keys sets it.

`prepare_intent(manual)` → server-side confirm with `pm_card_visa` (allowed in test mode) →
`authorize(existing_hold)` adopts and returns `expires_at` (the first time the field is real) →
`capture(hold)` → `refund`; `prepare_intent(automatic)` → confirm → `capture(existing)` adopts →
`ch_`; `void` twice is success; `onboard_payee` creates an Express account and an Account Link
whose URL starts with `https://connect.stripe.com/`; `payee_standing` reads it back
(`payouts_enabled == false`). Runs nightly and before release (spec 010 OQ-PR-06 default), not on
every PR.

### 11.4 Playwright — `apps/web/e2e/checkout/`, config `playwright.checkout.config.ts`

**Built, and green against real Stripe TEST mode.** §11.5 lists the facts about the real rail
that a spec must know.

A second Playwright **config** — not a project. `globalSetup` is config-level in Playwright (there
is no `TestProject.globalSetup`), so two postures that boot different stacks cannot share one file.
`e2e/checkout/global-setup.ts` boots with `EVER_NOW_RAIL=stripe`,
`STRIPE_SECRET_KEY=$STRIPE_SECRET_TEST_KEY`, `STRIPE_PUBLISHABLE_KEY=$STRIPE_PUBLISHABLE_TEST_KEY`,
and `STRIPE_WEBHOOK_SECRET` **minted per run**. Keys are
sourced from the environment, never written into the repository, never printed. Database
`ever_now_e2e_checkout`, ports 8892/8893, created on first run. Without the keys it skips **loudly and
by name**, listing what each absent spec would have proved. The boot machinery — build,
staleness refusal, port checks, the worker liveness gate — is shared with the fake stack through
`bootStack()`.

| spec | what it holds |
|---|---|
| `posture.spec.ts` | The preconditions, each with a control: a rail is installed and `terms` says so; a signed-out direct bid is `401` (D77's gate runs FIRST) while an authenticated one is `402`, and the same seller's market still reads `200`; `mode` is `test` on the response **and** on the row; the client secret is a real `pi_…_secret_…`. |
| `webhook-signature.spec.ts` | The control the whole folder rests on: wrong secret, altered-after-signing, stale timestamp, and no signature are each `400` and move nothing — then the same body correctly signed books. The platform secret does not open the payee endpoint. |
| `element-bid.spec.ts` | The spine (steps 1–3 below). |
| `claim-and-activation.spec.ts` | The capture lane — a different Stripe event through the same routing table: a claim reaches `succeeded`, mints the seller's account and lands on the public board; D93's $5 activation mints an account with no handle and **no board row**, and `/pay/return` never renders the account ULID (D86). A second activation is `409`. |
| `release-and-capture.spec.ts` | What happens **at Stripe**: the outbid buyer's PI goes `requires_capture → canceled` (winner's asserted unchanged); the rewound close captures the winner's to `succeeded` with a charge (loser's asserted still `canceled`). |
| `hosted-fallback.spec.ts` | Step 5 below. |
| `replay.spec.ts` | Step 4 below, with all three guards removed one at a time. |

1. **The real Element.** Seed a seller; open the round (a bid on an IDLE listing is a buy-now, so
   without this the "the bid leads" assertion would be about a sale); `goto /@{seller}`; assert the
   form's `data-checkout-mode="element"`; press "Place bid" with no email → *"Enter the email
   address this purchase belongs to"* and **no request made**; email; figures ($70.00 / $3.50 /
   $73.50) and all five disclosures verbatim, asserted by COUNT as well as by phrase;
   `frameLocator('[data-payment-element] iframe')` → `#payment-numberInput` etc.; the ToS gate
   refuses a press and does not move the checkout; tick; submit; *"authorised"*, never "placed".
2. **Feed the REAL PI through the signed route.** The PaymentIntent is read from
   `checkout_intent.rail_ref` by SQL — `GET /v1/checkout/intents/{id}?token=` deliberately does
   **not** serve it (§11.5). Fetch the PI from Stripe with the test key, build a real-shaped
   `payment_intent.amount_capturable_updated` event around the real object, sign
   `HMAC(secret, "<t>.<body>")`, `POST /v1/webhooks/stripe`.
3. **Assert the product**, each absence with its control: before the delivery the checkout is still
   `pending`, no account exists and no bid is on the books — *after* it, all three flip; the leader
   patches into the open page live over SSE; exactly one payment leg under the checkout's own
   idempotency key (control: an unrelated key has none); `ever_now_rail_call` shows **one** `authorize`
   against the checkout's own PI and the PI is still `requires_capture` — the adopt; zero CSP
   violations, with a control that fires one; the emailed sign-in link reaches the account the bid
   booked to.
4. **Replay.** The same event id → `200` with `replay: true` and the first outcome, nothing twice.
   A *different* event about the same payment gets past the delivery guard and is stopped by the
   checkout's state. Then **both guards are deleted by hand** and the booking path runs again in
   full: the auction's `p_auction.bid_claim` answers the checkout's key with its recorded response
   and no effects, so it stays at one leg, counted rather than read off a balance (repo rule 2.2).
   `ledger_idempotency` is not reached on that path; it is proved alone in
   `crates/ledger/tests/integrity.rs` and `crates/integration-tests/tests/rail_dispatch.rs`. A
   genuinely different purchase moves the same counter, so every "unchanged" is a claim about a
   number that can change.
5. **Hosted fallback trigger.** `page.route('https://js.stripe.com/**', abort)` → the status names
   the trigger (the button alone proves nothing — it is visible on every prepared checkout), the
   pay control stays disabled, the click moves one row to `surface=hosted` with a `cs_` reference,
   the element's PI is **`canceled` at Stripe**, and the hosted URL answers `200`. Plus the race a
   buyer creates: a checkout whose element payment already went through is refused `409` and its PI
   is untouched. Driving Stripe's hosted page is out of scope — and now demonstrably has to be:
   Stripe refuses `POST /v1/payment_intents/{id}/confirm` on a Checkout-created intent
   (*"You cannot perform this action on PaymentIntents created by Checkout"*), so there is no
   server-side path to completing one.
6. **Honesty** (the `route.fetch()`-then-`abort()` "we don't know" copy) is **not** built. It is
   held by `checkout.test.ts` at the unit level against the real state machine, and the e2e budget
   went to the money assertions instead. Named here rather than dropped.

`check-e2e-run.mjs` can be pointed at either report (`--report` / `--manifest`); the checkout one
only on a run that had the keys, because that checker refuses any report containing a skip.

### 11.5 Facts a test against the real rail must know

1. **A rail's migrations are applied by `ever_now_checkout::rail_migration_sets()`**, from
   `crates/api/src/plugins.rs`, because a rail is composed by `compose::build`, not registered with
   the plugin host — so `every_plugin_migration_set_is_registered`, which walks the host's plugins,
   cannot see `payments-stripe`. The test that guards it names the schema literally: a test
   comparing against the same function would agree with it by construction. Without it every
   checkout answers `503 … relation "p_payments_stripe.customer_pending" does not exist`.
2. **`GET /v1/checkout/intents/{id}` does not serve `rail_ref`**, and should not — the response
   ends up in browser history. The specs read the row.
3. **Hosted Checkout may be served from the account's own custom domain** (a CNAME onto
   `hosted-checkout.stripecdn.com`), not `checkout.stripe.com`. `serve.mjs`'s `form-action
   https://checkout.stripe.com` is inert for such an account (the fallback is a `location.href`
   navigation) — see `docs/security/payment-page-scripts.md`.
4. **A capture's `ever_now_rail_call` is keyed on the CHARGE, not the intent** (the charge is what
   refunds and transfers are made against), and **a release records no rail reference at all**
   (`Outcome::RecordOnly(None)`), so it is found by payer.

Also worth knowing:

- **`data-checkout-mode` means two different things on one page** — the bid form's lane
  (`element`/`direct`) and the checkout's test-mode banner — so an unscoped
  `[data-checkout-mode]` locator is ambiguous. Nothing in the product reads it ambiguously
  (`checkout.js` scopes to `[data-checkout]`, `market.js` reads it off the form).
- **`domain_ref` is never served for an activation**, because for an activation it is the raw
  account ULID (D86): `checkout::produced` answers `null`, and `/pay/return` says the account is
  active without naming it. A page that does not render a value it was sent is one refactor away
  from rendering it.
- **Stripe warns on every run** when the account has no verified domain, so Apple Pay is excluded
  from the Payment Element.

### 11.6 The regression tests for §0.2

Three files, and each one exists because deleting the thing it tests left every other test green.

| file | what it holds | control |
|---|---|---|
| `crates/integration-tests/tests/checkout_money_completion.rs` | the four mechanisms of §0.2 rows 1–4, asserted on the JOB'S OWN ROW and on the RAIL'S own answer: the transfer job reaches `completed` (PARKED is the failure shape that no dashboard shows); the transfer handler discharges what the settle credited; a refused buyer's payment is `Cancelled` at the rail; a payment nothing ever delivered is booked by the sweep alone; a row BEHIND an unreconcilable one is reconciled in the same pass | each test opens with the state before the mechanism runs — `pending`, `owed < 0`, `Held` — so "it changed" is a claim about a number that can change |
| `crates/api/tests/checkout_token.rs` | a wrong token and an absent token are `404` on the read, and a wrong token cannot start the hosted fallback (which VOIDS the element payment) | the right token is `200` on the read and gets PAST the gate on the fallback — without which "404" is also what a broken route answers |
| `crates/plugins/auction/tests/rounds.rs` (extended) | D79 + D76 consequence 1: refusing before the slot ends, and after the window closes, are both refused | the same call INSIDE the window is accepted |

`crates/checkout/src/disclosures.rs` carries the pairing test that keeps the refusal copy and
`REFUSAL_REFUND_IS_AUTOMATIC` from drifting apart, and `crates/api/src/checkout.rs` the four unit
tests that pin which `X-Forwarded-For` hop the per-origin limit is keyed on.

## 12. Config, env, deploy — and how a deployment stays in TEST mode

| variable | process | meaning |
|---|---|---|
| `EVER_NOW_RAIL=stripe` | api, worker | selects the rail; both read it through `MoneyScope::from_env` (pinned equal) |
| `EVER_NOW_PLATFORM_ENTITY=<entity>` | api, worker | the merchant of record (D66); stamped on every entry and every checkout row |
| `STRIPE_SECRET_KEY` | api, worker | the entity's secret (env NAME from config; value from the deployment's secret store, as a Kubernetes Secret) |
| `STRIPE_PUBLISHABLE_KEY` | api | served in the intents response; the web never sees it at build |
| `STRIPE_WEBHOOK_SECRET`, `STRIPE_CONNECT_WEBHOOK_SECRET` | api only | the two endpoint secrets |
| `EVER_NOW_PAYMENTS_STRIPE_CONFIG` | api, worker | optional multi-entity JSON (D66) |
| `EVER_NOW_STRIPE_LIVE_MODE_ACK` | api, worker | **absent = test only** (see below) |
| `EVER_NOW_LINKAGE_PEPPER` | api, worker | the key card identities are digested under. **Absent = no card identity is recorded at all**, and D10's shared-instrument linkage has no input; the rail warns at boot and `linkage_ready` is `false`. Any long random value, generated once per environment and never shared — anyone holding it can recompute this deployment's linkage keys. Rotating it orphans every digest already stored (the same card reads as two), which is the right default: a pepper is rotated because it may have leaked, and a leaked pepper makes the old digests exactly the reusable identifier they were meant not to be. **There is no backfill** — the fingerprint lives at Stripe on charges already made, so identity is only ever recorded from the moment the pepper exists |
| `EVER_NOW_WEB_URL` | api | already exists; `return_url`, Account Link URLs |
| `EVER_NOW_TRUSTED_PROXY_HOPS` | api | how many proxies in front of this process wrote `X-Forwarded-For`. **1 by default**, which takes the RIGHTMOST hop — the address the nearest trusted proxy observed, and the only one a caller cannot forge. Raise it only for a deployment that really has more; each hop you trust is a hop an attacker may forge if it is not there |
| `EVER_NOW_REQUIRE_STRIPE` | tests | `1` turns the Stripe integration test's skip into a failure. Set by the `checkout-stripe` CI job, which is the only place the keys exist |
| `EVER_NOW_RAIL=ever-pay` (alias `EVER_NOW_PAYMENTS_PROVIDER=ever-pay`) | api, worker | selects **Ever Pay** as the provider (Ever Pay spec 008); both variables set and different refuses to boot. `payments-stripe` stays compiled in and selectable |
| `EVER_PAY_API_BASE` | api, worker | where the server calls Ever Pay (in-cluster: `http://ever-pay-server.<ns>.svc:8790`); defaults to `EVER_PAY_URL` |
| `EVER_PAY_URL` | api, worker | Ever Pay's public origin, the only one a browser is told; defaults to the API base |
| `EVER_PAY_SECRET_KEY` | api, worker | an `sk_…`/`rk_…` Ever Pay key; `pk_…` refuses; classified test/live by prefix like Stripe's |
| `EVER_PAY_WEBHOOK_SECRET` | api only | the secret of the Ever Pay endpoint `POST /v1/webhooks/ever-pay` (one secret: Ever Pay signs payer and payee events alike); in-cluster the endpoint is `http://ever-now-api.<ns>.svc:8080/v1/webhooks/ever-pay`, which Ever Pay's `EVER_PAY_WEBHOOK_ALLOW_HOSTS` must name, created with `include_snapshot: true` |
| `EVER_PAY_LIVE_MODE_ACK` | api, worker | **absent = test only**: a live Ever Pay key needs `D81-counsel-signed`, the same gate |
| `EVER_PAY_IT_URL`, `EVER_PAY_IT_KEY` | tests | point `crates/plugins/payments-ever-pay/tests/live.rs` at a running Ever Pay (fake rail); unset, it is `#[ignore]`d |

**TEST mode until D81 lifts.** `StripeRail::from_parts` classifies each entity's key by prefix
only (`sk_test_`/`rk_test_` → `Test`; `sk_live_`/`rk_live_` → `Live`; anything else → boot
refusal naming the variable, never the value). A `Live` key boots **only** if the entity's config
says `live_allowed: true` **and** `EVER_NOW_STRIPE_LIVE_MODE_ACK` equals the literal
`D81-counsel-signed` — a value an operator must type, not a boolean that a template can default.
Otherwise the boot refuses with *"live key found for `{entity}` but D81's counsel gate has not been
acknowledged"*. The mode is logged at boot, returned on every intents response (`mode`), rendered
as a banner by the web, and stored on every `checkout_intent.rail_mode` so a test-mode row can
never be mistaken for real money in a report. The k8s manifests carry the test keys and no ACK;
flipping to live is a change to two secrets and one variable in the GitOps repository — one
commit, one review, after counsel.

Local, from a local env file you create with your Stripe test keys: `set -a; . ./stripe-test.env;
set +a; export STRIPE_SECRET_KEY=$STRIPE_SECRET_TEST_KEY STRIPE_PUBLISHABLE_KEY=$STRIPE_PUBLISHABLE_TEST_KEY`;
`stripe listen --forward-to 127.0.0.1:8890/v1/webhooks/stripe` prints a `whsec_` for
`STRIPE_WEBHOOK_SECRET` (the CLI is installed). Tests self-sign instead (deterministic; CI runners run
nothing interactive).

Deploy: `api` gets all five secrets; `worker` gets `STRIPE_SECRET_KEY` only; `web` gets nothing.
Stripe's dashboard endpoints point at the **API** ingress (§5.1). Rollback: `EVER_NOW_RAIL=fake` is
refused outside demo mode by design, so rollback is the previous image with the same env — the
checkout routes answer `503` and the bid sheet renders direct mode, which under `EVER_NOW_RAIL=stripe`
answers `402`; the site is readable and nothing books. Every migration is additive (new tables and
nullable columns); none needs a down.

## 13. What each ruling gets, in one table

| ruling | where it lands |
|---|---|
| D2 no stored value | Express holds the seller's money; `Transfer` moves it there; Ever Now renders (`/dashboard/payouts`) |
| D30 seam | `CheckoutRail` and the two request fields are rail-neutral; the fake implements them |
| D32 / D72 §2.6 | §4.3 fee, rounded up, `fee_at_rate`; `Settle`'s cross-check still applies |
| D55 / D11 / D80 / D90 / D93 | five **separate** config fields, all 500 today; the D90 blind-spot test sets them apart |
| D66 | `platform_entity` on `checkout_intent`, per-entity config and secrets, `/{entity}` routes, statement descriptor `EVER NOW` |
| D67 | async-stripe stays rc.8 exact; the verifier adds no rc crate |
| D76 / D78 / D79 | the window is enforced at **both** ends (`dispute_release`) and disclosed at checkout; a refusal is free and counted. D76's unattended full refund is **ruled and not in force** — `engine::REFUSAL_REFUND_IS_AUTOMATIC` says so, the checkout copy is derived from it, and the gap is listed in [ledger-and-money-path.md](ledger-and-money-path.md#checkout-and-refusal) |
| D77 | Express only; the facilitated rail untouched and still refusing |
| D81 | test mode gated by the ACK literal; legal versions on every checkout row |
| D83 | Element primary, hosted fallback with three defined triggers, exercised; webhook is authority; `/pay/return` always; PCI inventory + tamper check |
| D86 | contact disclosure at checkout; the reveal at settlement stays with the notify plugin (§14) |
| D89 | block-is-the-unit disclosure; no partial refund anywhere in this design |
| D91 / D92 | transfer at **window close + guard**, tier 0 = 72 h config; no transfer at win exists |
| Constitution III / rules 2.1, 2.2 | every state is a fact; every absence test in §11 has its control; `bid_claim` + `ledger_idempotency` + event id are three independent guards |

## 14. Deliberately left out, and why

- **Agent / off-session purchases (D83 §5).** The mandate is *captured* (D93) but nothing
  charges against it: no one-click bids for returning humans either, because an off-session MIT
  can come back `requires_action` and today that would park a job the buyer never hears about.
  The seam is `authorize(existing_hold: None)` + `store::default_instrument`, both present.
- **Stripe Identity / tier promotion (D91 a, b).** Tier 0 for all; `set_tier` exists. Designed,
  not built: `specs/026-identity-verification/` (opt-in, seller-paid, price unset until read from
  Stripe's pricing page).
- **Instant payouts and the `Payout` command's scheduling (D91 c); seller payout-frequency
  preference (D55).** Express pays weekly by Stripe's schedule; the absorbed 1.5% is a config row
  nobody reads yet.
- **Disputes / chargebacks beyond recording** (D72 §2.2; the staff surface is not built): inbox rows, counted,
  unresolved by design.
- **The relay and the email reveal at settlement (D86 §1–2)** live in the notify plugin, not here
  (see [notifications.md](notifications.md)); the reveal must **not** ride the public
  `seller/{handle}` topic. Only the checkout disclosure is here.
- **Non-USD** (D72 schema is ready; the rail maps USD only).
- **Handle reservation for signed-out claims** (spec 009 OQ-SA-04 unruled): availability checked
  twice, refunded on conflict.
- **Driving Stripe's hosted page in e2e** — and it is the ONLY way to complete a
  hosted session: Stripe refuses a server-side confirm on a Checkout-created PaymentIntent
  ("You cannot perform this action on PaymentIntents created by Checkout"), so there is no
  headless path. **Apple/Google Pay** (needs domain registration — Stripe warns about it on every
  e2e run); **Stripe Tax**; **`report-to` CSP telemetry**.
- **Migrating `payer`/`payee` to `AccountId`/`RailRef`** — `MoneyCommand` still carries them as
  strings; the bridge is extended, not replaced.

## 15. Outbound webhooks — the events this product sends

Everything above this line is **inbound**: Stripe telling us a payment moved, and §5 being the
authority that books it. This section is the other direction — Ever Now telling an operator's own server
that something happened on their market. The two share a word and nothing else, which is why the
code keeps them one file apart with a note at the top of each (`crates/api/src/webhooks.rs` receives;
`crates/api/src/webhook_desk.rs` registers where we send).

### 15.1 The shape

A plugin, like everything else: `crates/plugins/webhooks`.

| Piece | Where | What it is |
|---|---|---|
| Signing | `src/sign.rs` | Standard Webhooks HMAC-SHA256 over `{id}.{timestamp}.{payload}` |
| The ladder | `src/ladder.rs` | 8 attempts — `0, 5s, 5m, 30m, 2h, 5h, 10h, 24h` — then give up |
| Endpoints + fan-out | `src/store.rs` | registration, the per-endpoint watermark, the tenancy boundary |
| Schema | `migrations/20260913160000_webhooks_schema.sql` | `p_webhooks.endpoint`, `p_webhooks.delivery` |
| The sender | `crates/worker/src/lib.rs` | `webhooks_once` + `send_webhook`, beside the notify pass |
| The desk | `crates/api/src/webhook_desk.rs` | `/v1/my/webhooks`, `/v1/my/webhooks/{id}/disable`, `/v1/events` |
| The console | `apps/web/src/routes/dashboard/index.tsx` | the webhook desk inside **Developers** |

What the plugin deliberately is **not** is the HTTP client. Outbound calls live in the worker, where
every other one already does, so this crate stays testable without a socket and a receiver's outage
cannot stall a transaction.

### 15.2 The signature is the part somebody else verifies

Standard Webhooks, not a scheme of our own:

```
webhook-id:        01M2EB6V8XMPD3DAXNRDBG1ACN
webhook-timestamp: 1757804400
webhook-signature: v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE=
```

signed over `{id}.{timestamp}.{payload}` with a `whsec_`-prefixed base64 secret. The id and the
timestamp are inside the signed content for the two attacks the payload alone does not stop:
replaying a captured delivery, and pointing one meant for another event at this one.

Two tests hold this, and the second is the one that matters:

1. `sign::tests::it_matches_the_standard_webhooks_worked_example` pins the **specification's own**
   published example, so the file is checked against the standard rather than against itself.
2. `apps/web/e2e/webhooks.spec.ts` stands up a real receiver on a loopback port, causes a real sale,
   and verifies the bytes **the worker put on the wire** with the `standardwebhooks` npm package —
   the specification's own JavaScript implementation. A signature only our code can verify is not a
   signature; it is a checksum. The same spec then re-verifies with one byte changed and requires a
   refusal, because a verifier that accepted everything would pass the first half perfectly.

**Sign at send time; never store a signature.** The standard gives a receiver a five-minute
tolerance on the timestamp and this ladder waits hours — a signature minted when the delivery row
was written and replayed on the sixth attempt is ten hours stale, refused by every correct receiver,
and logged by them as "invalid signature" and by us as nothing at all.

### 15.3 The ladder is fixed, and it ends

Eight attempts, the reference schedule, the last a day out — **not** exponential backoff with
jitter, because an operator has to be able to answer *"when will you try again?"* without reading
our source. And it ends: a delivery that has failed for a day will not succeed on the thirtieth
attempt, and a ledger that retries forever is a queue that never drains.

Non-2xx is an **attempt**, not a give-up: a 4xx from a receiver is usually their deploy. An endpoint
is disabled only after **five consecutive** give-ups (`ladder::DISABLE_AFTER_CONSECUTIVE`), read back
from the last five settled deliveries rather than from a counter — a running total is lost by a
restart and would only ever see one replica's share.

A disabled endpoint is **kept**, never deleted, and the console lists it. "Why did my integration
stop" is the commonest support question a webhook product gets, and the row is the answer.

### 15.4 The tenancy boundary — `store::owned_topics`

**An endpoint is sent its own account's events and nobody else's.** It is worth stating plainly
because it is the defect this design is most likely to grow back.

A fan-out that reads every live endpoint and every committed outbox row and joins them on nothing
sends one operator registering one webhook every **other** seller's bids, sales, refunds and
contact exchanges. `GET /v1/events` has the same exposure somewhere worse: without the ownership
rule, any signed-in caller, API key included, could read the whole product's event stream by
asking.

Ownership is decided by topics whose **name contains their owner**:

| Topic | Owner |
|---|---|
| `account/{id}` | that account |
| `money/{id}` | that account (refunds where they are the payer) |
| `seller/{handle}` | the account holding that handle (`account.handle` is `UNIQUE`) |

Everything else is refused, **including topics that do not exist yet** — `tag:…` and `boards/…` are
public aggregates belonging to nobody, and `slot/…` is a conversation between two parties whose
sides can only be resolved by reading `p_auction`'s tables from this plugin, which the plugin rule
does not permit and a deployment without that plugin could not satisfy. An operator will ask for
slot events, and the answer is a seam the auction plugin publishes through — not a join across
schemas here.

Fail-closed is the whole point: the other default, *deliver anything unclassified*, costs somebody
else's data, and would ship the same leak silently the day a topic was added.

The rule lives in one function and **both** surfaces call it — the fan-out and the replay. A replay
is a delivery the receiver pulls instead of being pushed, so the two must answer identically: a
replay returning more than the deliveries did is a way to read past the boundary by asking politely,
and one returning less silently loses the events it exists to recover.

### 15.5 The fan-out, and the watermark

Committed outbox rows become delivery rows addressed to the endpoints that asked for that type.
Two properties make it safe to run from three worker replicas at once:

- **The claim is the unique index.** `(endpoint_id, outbox_id)` is `UNIQUE`; a pass claims work by
  inserting that pair and treats a conflict as "somebody else owns this". At-least-once transport
  with an at-most-once claim is what *"each subscriber sees each event once"* means.
- **The watermark is per endpoint, not global.** Excluding outbox rows with
  `NOT EXISTS (SELECT 1 FROM delivery WHERE outbox_id = o.id)` would leave every other endpoint
  permanently unable to receive an event the moment one endpoint was addressed it. Two subscribers
  would divide the event stream between them at random: each integration works when tested
  alone and silently loses half its events the day a second one is registered.

`since_outbox_id` is stamped at registration with the newest row that exists then, because a
subscription means *"what happens from now on"* — without it a fresh endpoint is sent every event
the product has ever emitted and, with a batch limit, never catches up.

### 15.6 The desk, and the secret that is shown once

| Route | Credential | Notes |
|---|---|---|
| `GET /v1/my/webhooks` | session **or** key | never a secret — `store::Endpoint` has no field for one |
| `POST /v1/my/webhooks` | session only | returns `secret` once; `403` to a key |
| `POST /v1/my/webhooks/{id}/disable` | session only | scoped by `account_id` **in the statement** |
| `GET /v1/events` | session **or** key | replay, `?after=` + `next_after`, capped at 200 |

Writes refuse an API key for the same reason the credential desk does: a key that could register a
webhook could point this product's events at an address its holder chose, and an agent with a spend
cap has no cap on where it sends data. The **read** is allowed to a key, because knowing where your
own events go — and replaying what you missed — is exactly what an integration does to recover.

`store::register` mints the secret and nothing reads it back, so either the creation response
carries it or nobody ever sees it. The console says so **before** it is minted, beside the button,
where somebody about to click can still get a clipboard ready. Showing it again would mean storing
it somewhere readable, and a signing key that can be re-read is a signing key in a support ticket.

`disable` answers one `404` for "not yours", "not there" and "already off" — distinguishing them
would turn the route into a way to enumerate other people's endpoint ids.

### 15.7 `https`, and the one exception

A webhook endpoint is an absolute `https` URL. `http` is refused because a signature proves who sent
a payload and does not hide it from anyone watching the wire.

**Loopback `http` is the exception** — `127.0.0.1`, `localhost`, `[::1]`. A payload that never leaves
the machine is not "in the clear" in any sense the rule is about, and the exception is what lets an
integrator run a receiver locally and see a real signed delivery before pointing this at production.
It is also what makes `webhooks.spec.ts` possible at all.

Matched by **host**, never by prefix: `http://127.0.0.1.evil.test/` starts with the same eleven
characters and is somebody else's machine. Userinfo is stripped first, so
`http://127.0.0.1@evil.test/` is refused too. Both have tests; both are the control for the
exception rather than decoration.

### 15.8 The payload

```json
{ "type": "time.slot_won", "timestamp": 1757804400, "data": { … } }
```

`data` is the committed outbox row's own JSON, verbatim. `webhook-id` is the **delivery** id, which
is what a receiver dedupes on — an at-least-once transport whose events could not be deduplicated
would make a correct receiver double-count.

### 15.9 What is not built

- **A firehose.** There is no way to subscribe to events the caller does not own, and there is
  deliberately no admin bypass.
- **`slot/…` events** — see §15.4. Named, not forgotten.
- **A delivery-attempt UI.** The `p_webhooks.delivery` rows hold every attempt with its status and
  error, but the console shows only the endpoint list; "show me the last 20 attempts" is the
  obvious next surface and the data is already there.
- **The live check (definition of done, criterion 6).** A real delivery to a receiver *from `now-dev`*
  needs the deployed environment, not this machine. The e2e proves the same path against a real
  socket locally; the live one is still owed.


## Sources

- **Outbound webhooks (§15):** `crates/plugins/webhooks/src/{sign,ladder,store,lib}.rs` and
  `tests/delivery.rs`; `crates/plugins/webhooks/migrations/20260913160000_webhooks_schema.sql`;
  `crates/worker/src/lib.rs` (`webhooks_once`, `send_webhook`); `crates/api/src/webhook_desk.rs`
  and `tests/webhook_desk.rs`; `apps/web/e2e/webhooks.spec.ts`;
  `apps/web/src/{server/my.ts,routes/dashboard/index.tsx}`; the Standard Webhooks specification
  (<https://www.standardwebhooks.com/>) and the `standardwebhooks` npm package the e2e verifies with.
- `crates/contracts/payments/src/lib.rs`; `crates/plugins/payments-stripe/src/{lib,config,rail}.rs`
  and `tests/stripe_test_mode.rs`; `crates/worker/src/{main,lib,rail}.rs`;
  `crates/plugin-host/src/apply.rs`; `crates/core/src/{ports,money,idempotency}.rs`;
  `crates/db/src/rail_calls.rs` and `migrations/20260901120000_rail_dispatch.sql`;
  `crates/plugins/auction/src/{engine,service,store}.rs`; `crates/plugins/ranks/src/lib.rs`;
  `crates/plugins/wallet/src/store.rs`; `crates/api/src/{lib,auth,market,claims,my,wallet,slots,plugins}.rs`;
  `crates/auth/src/lib.rs`; `crates/db/migrations/20260830230000_core_identity.sql`.
- `apps/web/serve.mjs`; `apps/web/src/live/{market,claim-quote}.js`; `apps/web/tools/build-*.mjs`;
  `apps/web/src/market/view.ts`; `apps/web/src/routes/{[handle],dashboard/index,login/verify}.tsx`;
  `apps/web/src/server/{my,session}.ts`; `apps/web/src/routes-runtime.ts`;
  `apps/web/e2e/{global-setup,helpers,authed-bid.spec,rank-claims.spec}.ts`.
- `docs/architecture/{payments-rail,testing-and-verification,ledger-and-money-path}.md`;
  `specs/010-durable-payment-rail/spec.md`; `specs/009-seller-activation/spec.md`.
- `Cargo.lock` (async-stripe rc.8 crate set; `hmac`, `sha2`, `subtle` present);
  `stripe version 1.45.0` on this machine.

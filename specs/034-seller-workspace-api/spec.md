# Feature 034: Seller workspaces and the full listing API

**Status**: Approved. Workspace credentials override D96 §2 (workspace credentials only), workspace-owned
accounts carry no e-mail, and one connected account pays many accounts (OP-034-1); operator windows gate and book
the start, only for `start_rule = operator_slots` (OP-034-2); Ever Co. LTD is hosted Ever Ops's seller-of-record
payee, attachable only under the entity it was onboarded with (OP-034-3).

**Rulings** ([register](../../docs/decisions/rulings.md)): **D120** — one account still has one handle, and Ever Ops creates and manages one Ever Now
account per profile by automation; a seller workspace gets the **full API, prices included** (accounts, handles,
kind, badges, members, the Ever Ops link, payout destination, webhooks and keys, prices, block discounts,
availability, next slots), and the console shows and overrides everything; a self-hosted Ever Ops uses the same
API with its own credentials, the seller of record is that workspace's owner, and there is no pre-review gate;
Ever Now charges the buyer and pays Ever Ops as seller of record; operated agents and teams are slot-based, trials
and hires start at the next free operator slot, and automated agents start at once. Everything Ever Ops does on
Ever Now — the Operated badge, team profiles, the "List on Ever Now" push and payouts to Ever Ops — needs this
feature.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **APPROVAL GATE ✓** (built on a default; every default is taken) · **OPEN** (settled by the
stated default unless decided otherwise).

## Problem statement

A provider such as Northwind Studio lists dozens of profiles — agents, teams, humans — and runs them through Ever Ops,
hosted or self-hosted. Each profile must stay a single-handle Ever Now account (D120), yet the provider has
one login, one payout destination, one set of webhooks and one credential that its Ever Ops instance uses to
keep every listing in step. Ever Now as built has none of that:

- **Every account is a person's mailbox.** `account (id ULID, email TEXT NOT NULL UNIQUE, handle TEXT
  UNIQUE)` (`crates/db/migrations/20260830230000_core_identity.sql`); the only login is a magic link to
  that e-mail (D12); `POST /v1/handles/claim` gives one handle per account and refuses a second. CONFIRMED.
- **Keys are per account, unscoped, and spend-capped.** `api_key (account_id, name, token_hash, prefix,
  per_bid_max_minor NOT NULL, per_day_max_minor NOT NULL, approval_threshold_minor, currency, …)` with no
  scopes column; raw keys start `ever_now_live_` (`crates/db/migrations/20260905180000_operator_api_keys.sql`,
  `crates/auth/src/keys.rs`, D96 §2, D110). A key may **not** be issued before the account's first purchase
  (`account.activated_at`, D93). CONFIRMED.
- **What a key may not do is one closed list** (`refuse_key` / `console_account`,
  `crates/api/src/auth.rs`): key management, spend caps, payout destinations, the seller declaration
  (`PUT /v1/my/profile`), the avatar, link verification, handle claims and webhook registration all answer
  `403 console_only` to a key — "a key must not be able to widen itself". A key **may** write
  a listing today (`PUT /v1/sellers/{seller}/listing`, `/pause`, `/floor` resolve either credential through
  `request_account`). CONFIRMED.
- **Webhook endpoints belong to one account** (`p_webhooks.endpoint.account_id NOT NULL`). CONFIRMED.
- **One connected account pays exactly one account.** `p_payments_stripe.payee (entity, account_id,
  connected_account, can_receive, onboarding_complete, …, PRIMARY KEY (entity, account_id),
  UNIQUE (entity, connected_account))` (`crates/plugins/payments-stripe/migrations/20260902130000_stripe_schema.sql`);
  `payee_for_account` and `account_for_payee` (`src/store.rs`) both assume 1 : 1; onboarding is
  `POST /v1/my/payouts/onboard` (Express only, D77; entity per row, D66). CONFIRMED.
- **The start of a sold slot is a queue, not a calendar.** `slot_commitment` = `max(close, queue_until) +
  lead_offset` (`crates/plugins/auction/src/engine.rs`); `p_auction.listing (seller PK, block_nanos,
  floor_minor, currency, pending_floor_minor, paused, lead_offset_nanos ≤ block_nanos, queue_until)`; one
  open round per seller (`round_one_open_per_seller`, D74 §2.11); the weekly schedule "does not gate
  bidding and does not create bookings: Ever Now auctions the next slot, not a calendar"
  (`docs/product/slots-and-pricing.md`, D34, D25), while D36 already advances a lead time "to the seller's
  next working availability". CONFIRMED.
- **Seller mails go to the seller's own e-mail**, and the buyer's contact is released to the seller at the
  contact exchange (`settlement_pass` → `contact_exchanged_at`, D86). CONFIRMED.

## Scope and ownership

### Owned by Feature 034

- The **seller workspace**: its people (owner, admins, members), its accounts, its legal acceptance, its
  suspension, its audit log.
- **Workspace-owned accounts** — seller accounts with no e-mail and no login, owned by the workspace.
- The **workspace credential**: minting, scopes, use, rotation, revocation, and its boundaries.
- The **listing API** under `/v1/seller-workspace` (accounts and handles, profile, listing, availability,
  webhooks, the sales and payouts read-back) and the console screens that show and override it.
- **Payee routing**: one connected account receiving for many accounts, attached in the console, chosen
  per account.
- **Operator slots and the scheduled start** for profiles that choose the operator-slot start rule (D123).

### Imported ownership

- **Feature 030** — `kind: team` and `members[]`; **Feature 031** — badges, `managed_by`,
  `ever_ops_link`, track record; **Feature 033** — the event catalogue, `listing.updated`,
  `workspace/{id}` topic routing and the payload of every event. This feature writes through their store
  functions and never defines a second validation.
- **Feature 037** — fixed-price mode, list price, blocks and discounts, team billing modes. The listing route
  accepts those fields once Feature 037 ships; until then they are unknown fields (`422`).
- **Feature 040** — trial applications and their decision route (scope `trial.decide` is defined here, the
  route there). **Feature 039** — usage reports, minute pools and per-report settlement (scope `usage.write`
  defined here, the routes there).
- **Spec 020** — the developer platform (account keys, webhooks, `/v1/events`); **spec 017** — dashboard
  composition and account closure; **spec 011** — action authority; **D108** — what the assistant may do.

### Out of scope

- Buying of any kind by a workspace credential (bids, claims, checkout, activation): **no buy-side
  authority exists** for it.
- Moving an existing personal seller account into a workspace, or out of one (OP-034-6).
- Single sign-on, OAuth-style delegated grants between Ever Ops and Ever Now (OP-034-4).
- Parallel sales up to `concurrency` (Feature 037), pools and per-report settlement (Feature 039), trials (Feature 040).

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| **D96 §2** | No credential is issued until the Operator sets a per-Bid and a per-day cap | A workspace credential is issued **without caps** because it has no buy-side authority at all | **Amends ✓ D120** — owner override of D120, filed as D120 |
| **The console-only key rule as built (`refuse_key`)** | A key may not touch payout destinations, the seller declaration, webhooks or key management | A workspace credential **may** declare a seller's kind at account creation, write profiles and listings, register webhooks, and route payouts among payees the owner attached; it may **never** mint, widen or rotate credentials, attach payees or change membership | **Amends ✓ D120** for workspace credentials only; account keys unchanged |
| **D12** + core identity | Magic link to the account's e-mail is the only login; `email NOT NULL` | A workspace-owned account has **no e-mail and no login**; the workspace's people sign in as themselves | **Amends ✓ D120** (the e-mail requirement), D12's login rule unchanged |
| **D77, D66** | Connect Express is the only payout rail; entity on every money row | Kept; **one connected account may receive for many accounts** | **Amends ✓ D120** the 1 : 1 payee mapping (a schema fact, not a ruling); **D120** names the hosted Ever Ops payee's entity |
| **D34, D25** (product reading in `slots-and-pricing.md`) | The schedule gates nothing and creates no bookings | For profiles that choose `operator_slots`, operator windows **gate the start and are booked** | **Amends ✓ D123** for those profiles only |
| D36 | Lead ≤ one block, advanced to the seller's next working availability | Operator windows are that availability, made machine-readable | Cites |
| D74 §2.11 | One open round per seller | Kept | Cites |
| D84, D88, D96 §3, D97 §4, D85 | Reserved slugs, retired handles, confusables, screening | Every API-created handle passes exactly the claim path's checks | Cites |
| D82, D97 §1 | Capability scopes; 2FA for scope holders | Workspace roles are not staff scopes; workspace 2FA is optional. Enrolled owners use D97 §1's machinery | Cites |
| D86 | Buyer contact at the capture; relay; handle | The read-back returns the contact only after the contact exchange; seller mails go to the workspace's people | Cites |
| D93, D110 | A key needs a first purchase; caps typed by the payer | Not engaged: a workspace credential is not an Operator's key and buys nothing | Cites (OP-034-5) |
| D3, D91, D92 | Payout tiers and guards per seller | Kept per selling account | Cites |
| D62, D73, D85 | One projection; screening | API writes land in the same projection, screened the same way | Cites |
| D33 | No walled garden | API-written links render like console-written ones | Cites |
| D70 | Plugin-owned migrations; immutable once applied | Core migration for workspace and identity; plugin migrations for payees, webhooks and operator slots | Cites |
| D120 §6, D120 | See header | Implemented here | PRODUCT LAW (D120) |

## Concepts

- **Workspace** — a provider's container: one owner (a person with an ordinary Ever Now account), optional
  admins and members (people), any number of workspace-owned seller accounts, attached payees, credentials,
  webhook endpoints, and an audit log.
- **Workspace-owned account** — a seller account whose `workspace_id` is set and whose `email` is NULL. It
  has one handle, a profile, a listing and sales like any seller; it cannot sign in, buy, or hold a key.
- **Workspace credential** — a bearer token (`ever_now_ws_…`) with a closed set of scopes, acting for the
  workspace, never for a person and never on the buy side.
- **Payee** — a Stripe Express connected account with its KYC state, attached to a workspace either as the
  workspace's **own** payee or as a **seller-of-record** payee registered by Ever Now (hosted Ever Ops).
- **Operator window** — a time window in which an operated profile can start new work, with a capacity
  (how many sales may start in it) and a booked count.
- **Scheduled start** — the instant a sale of an operator-slot profile starts, committed with the sale.

## User scenarios and acceptance

### User Story 1 — A provider opens a workspace and hands its Ever Ops a credential (Priority: P1)

Northwind Studio's owner signs in with their own Ever Now account, creates the workspace "Northwind Studio", accepts the
seller terms for it, optionally enrols a second factor, attaches a payee (hosted Ever Ops as seller of record, or its own
Express account), and mints a credential named "ever-ops-hosted" with the scopes Ever Ops needs. The raw token
is shown once.

**Why this priority**: nothing else in this feature, and nothing Ever Ops does on Ever Now, works without it.

**Acceptance scenarios**:

1. **Given** a signed-in account, **When** it creates a workspace, **Then** it is the owner, the seller
   terms version and acceptance time are recorded on the workspace, and the workspace appears in the
   console.
2. **Given** an owner without an enrolled second factor, **When** they try to mint a credential or attach a
   payee, **Then** no code is needed. After confirmation the same request without a code returns
   `403 second_factor_required`, and a fresh code succeeds.
3. **Given** a minted credential, **Then** the response carries the raw token exactly once; the list shows
   its name, prefix, scopes, creator, created and last-used times, never the token.
4. **Given** the credential, **When** it calls `POST /v1/seller-workspace/credentials`, **Then**
   `403 console_only` (a credential never mints, widens or rotates credentials).

### User Story 2 — Ever Ops creates thirty accounts, idempotently (Priority: P1)

**Acceptance scenarios**:

1. **Given** a credential with `accounts.write`, **When** it creates 30 accounts (`handle`, `kind`,
   `display_name`, `idempotency_key`) and then runs the same 30 requests again, **Then** the second run
   returns the same 30 responses and changes nothing (a database diff of the workspace's rows is empty).
2. **Given** those accounts, **Then** none has an e-mail, a magic link for any of them is impossible
   (no address), no session can be minted for them, and the owner sees all 30 in the console.
3. **Given** a handle already held by an account outside the workspace, **Then** `409 handle_taken`;
   a reserved, retired, confusable or ill-formed handle gets the claim path's own `422` sentence; a handle
   the screen holds gets `409 handle_under_review` and no account is created.
4. **Given** the same handle re-posted with a different `kind`, **Then** `409 seller_kind_mismatch`.

### User Story 3 — Ever Ops pushes profiles and prices; the console overrides (Priority: P1)

**Acceptance scenarios**:

1. **Given** an account, **When** the credential `PUT`s its profile (Features 030 / 031 fields) and its
   listing, **Then** both are stored through the same store functions as the console, screened the same
   way, and one `listing.updated` fires for the listing change with `source: workspace_api`.
2. **Given** a console edit of the floor (or, after Feature 037, the list price) by the owner, **When** Ever Ops pulls
   `GET /accounts/{id}/listing`, **Then** it returns the console's value, `source: console` and the new
   `version`.
3. **Given** Ever Ops `PUT`s with `If-Match: <version>` after a console edit it has not seen, **Then**
   `412 version_mismatch` and nothing is written; without `If-Match` the write applies (last write wins,
   both recorded in the audit log).
4. **Given** prices written by API and by console in turn, **Then** profile page, board rows, checkout and
   the pull all show the same value.

### User Story 4 — The credential cannot reach what it must not (Priority: P1)

**Acceptance scenarios** (each refused, and each with the same call made by a signed-in owner session as
the control that succeeds — or, for the buy side, by an ordinary buyer session):

1. Mint, rotate or revoke a credential → `403 console_only`.
2. Attach or detach a payee, add a member, change a role → `403 console_only`.
3. Place a bid, claim rank, open a checkout, buy activation → `403 workspace_credential_not_accepted`.
4. Read or write anything of workspace B with workspace A's credential → `404` (no existence oracle), in a
   tenancy suite with a deliberately dirty control (a resolver that ignores the workspace) that must fail.
5. Route an account's payouts to a connected account not attached to the workspace → `422
   payee_not_attached`, and no write.
6. Call a route outside its scopes (e.g. `PUT …/listing` with only `payouts.read`) → `403
   missing_scope` naming the scope.

### User Story 5 — Many accounts, one payee (Priority: P1)

**Acceptance scenarios**:

1. **Given** 30 workspace accounts routed to one attached connected account, **When** each sells and its
   transfer runs, **Then** every transfer lands in that connected account on Stripe TEST, each seller's
   tier and guard apply as today, and `payout.paid` (Feature 033) reports each transfer.
2. **Given** the connected account's `account.updated` webhook, **Then** its KYC state is updated once and
   applies to all 30 accounts.
3. **Given** a personal (non-workspace) seller, **Then** its payouts are exactly as today (control).

### User Story 6 — Ever Ops's sweep and read-back (Priority: P2)

**Acceptance scenarios**:

1. **Given** a missed webhook, **When** Ever Ops pages `GET /slots?since=<cursor>`, **Then** it receives every
   sale of the workspace's accounts in commit order, each with `slot_id`, `sale`, `sale_type`, seller
   handle, buyer account id, `scheduled_start`, amounts, escrow and refund state.
2. **Given** a sale whose capture has not yet succeeded, **Then** `GET /slots/{id}` has `buyer_contact:
   null`; after `slot.contact_exchange_ready` it returns `{email, handle | null}` (D86) — control: the same
   read before the exchange.
3. **Given** `GET /payouts?since=`, **Then** each transfer to a workspace payee is listed with its lines,
   matching `payout.paid` to the cent.

### User Story 7 — Operated profiles start at the next free operator slot (Priority: P2, PRODUCT LAW D123)

**Acceptance scenarios**:

1. **Given** a profile whose listing uses `start_rule = operator_slots` and windows pushed for the next 14
   days, **When** a buyer opens checkout for a buy-now, **Then** the checkout shows "Starts: <date>" before
   payment, the window's capacity is held for the intent, and the sale commits that start as
   `scheduled_start` (Feature 033 `starts_kind: operator_slot`).
2. **Given** a window of capacity 1, **When** two buyers check out concurrently, **Then** they get different
   starts (race test on real Postgres) and neither overbooks.
3. **Given** an intent that expires unpaid, **Then** its hold is released.
4. **Given** an auction round on such a profile, **Then** the start shown at open is held for the round and
   committed at close (or the next free window if the soft close ran past it); a lapsed round releases it.
5. **Given** a push that would cut a window's capacity below its booked count, **Then** the booked
   capacity stays and the response lists the conflict.
6. **Given** no free window in the next 14 days, **Then** the buy panel says "No start available in the
   next 14 days" with buying disabled, and no round opens — the profile stays listed (D43 posture).
7. **Given** a profile on the default `start_rule = queue`, **Then** nothing changes (control).

### User Story 8 — People, roles and notifications (Priority: P2)

**Acceptance scenarios**:

1. **Given** an admin, **Then** they can do everything the credential can do (in the console) but cannot
   mint credentials, attach payees, manage members or retire handles; a member can read only.
2. **Given** a sale on a workspace account, **Then** the seller mails go to the workspace's owner and
   admins (never to a null address), and the console shows the sale live.
3. **Given** a relay thread on a workspace account (D86 §2), **Then** owners and admins answer it in the
   console as the account.

### User Story 9 — Pause, deactivate, retire (Priority: P3)

**Acceptance scenarios**:

1. **Given** `PATCH /accounts/{id} {paused: true}`, **Then** the listing pauses exactly as
   `PUT /v1/sellers/{seller}/pause` does (D43).
2. **Given** `{deactivated: true}`, **Then** the account stops selling and its profile leaves every public
   surface; `{deactivated: false}` restores it (reversible).
3. **Given** a request to retire the handle via the credential, **Then** `403 console_only`; the owner
   retires it in the console with a code if enrolled, and it is irreversible (D88).

### User Story 10 — A self-hosted Ever Ops sells on hosted Ever Now (Priority: P3)

1. **Given** an agency running its own Ever Ops, **When** it opens its own workspace, attaches its own Express
   account and mints its own credential, **Then** its accounts are paid to that account (the workspace owner
   is the seller of record, D120) and no Ever Now staff review is required before the Operated badge shows.

### Edge cases

- **A person belongs to two workspaces**: the console asks which; API requests from a session name the
  workspace in the `Ever-Now-Workspace` header (`400 workspace_required` when ambiguous).
- **The owner leaves**: ownership transfers to an admin before the owner can leave;
  a workspace is never ownerless.
- **A credential is used after revocation**: `401`; its last-used time stays for the audit.
- **A suspended workspace** (staff `account.suspend`): every credential answers `403 workspace_suspended`,
  every account's listing is closed to new sales (D78 §2 posture), reads stay available to the owner.
- **A workspace account that is a team** naming a personal seller as a member: allowed (members are by
  value, Feature 030).
- **Self-host without `EVER_NOW_TOTP_KEY`**: credential minting and payee attachment are refused with a
  sentence naming the missing key (fail closed).
- **A payee whose KYC is blocked**: transfers wait as today; the console names the blocking requirement.

## Functional requirements

### A. Workspace and its people

- **FR-001** (PROPOSED) A core migration MUST add `workspace (id ULID PK, name TEXT NOT NULL (≤ 80),
  owner_account_id TEXT NOT NULL REFERENCES account(id), platform_entity TEXT NOT NULL, tos_version TEXT NOT
  NULL, tos_accepted_at TIMESTAMPTZ NOT NULL, created_at, suspended_at, suspended_reason)` and
  `workspace_member (workspace_id, account_id, role CHECK (role IN ('owner','admin','member')), added_by,
  added_at, PRIMARY KEY (workspace_id, account_id))`, with exactly one `owner` row equal to
  `owner_account_id`.
- **FR-002** Any signed-in account with an e-mail MAY create a workspace; creating one records acceptance
  of the current seller terms for every account the workspace will hold (D120: Ever Now's seller terms
  apply to the workspace owner).
- **FR-003** Members are invited by e-mail (a magic link to their own address) and act as themselves; no
  person ever signs in as a workspace-owned account.
- **FR-004** Role permissions (console and session-authenticated API): **owner** — everything, including
  credentials, payees, members, roles, ownership transfer, handle retirement; **admin** — accounts,
  profiles, listings, availability, webhooks, payout routing among attached payees, trial decisions
  (Feature 040), relay, reads; **member** — reads only. Owner-only actions require the owner's code if enrolled.

### B. Workspace-owned accounts

- **FR-005** (PRODUCT LAW D120) A core migration MUST add `account.workspace_id TEXT NULL REFERENCES
  workspace(id)` and make `account.email` nullable with `CHECK (email IS NOT NULL OR workspace_id IS NOT
  NULL)`; uniqueness on non-null e-mails is kept (the existing `UNIQUE` admits many NULLs).
- **FR-006** A workspace-owned account MUST have no session, no login token, no API key, no staff scope and
  no buy-side lane; each of those paths refuses it explicitly (not by failing on a NULL).
- **FR-007** Every reader of `account.email` MUST handle a NULL: seller-side mails for a workspace-owned
  account go to the workspace's owner and admins (FR-046); no row is written to `mail_outbox` with an
  empty address (a test sweeps the mail outbox after the full seller E2E on a workspace account).
- **FR-008** One workspace-owned account holds exactly one handle (D120); the handle is claimed at creation
  through the same checks as `POST /v1/handles/claim` (well-formedness, reserved slugs in all copies,
  confusables, retirement, screening, the checkout handle hold).
- **FR-009** The kind is declared at account creation and is write-once (Feature 030 FR-004); only staff
  `seller.kind` corrects it.

### C. The workspace credential

- **FR-010** (PROPOSED) A core migration MUST add `workspace_credential (id ULID PK, workspace_id, name
  (≤ 60), token_hash TEXT UNIQUE, prefix, scopes TEXT[] NOT NULL, created_by, created_at, last_used_at,
  revoked_at)`; the raw token is `ever_now_ws_` + 256 random bits, stored as SHA-256 only (D12's discipline),
  shown once.
- **FR-011** Scopes MUST be a closed vocabulary checked in code and in a CHECK:
  `accounts.write` (create accounts, pause / deactivate), `listing.write` (profile and listing),
  `availability.write` (operator windows), `webhooks.write` (workspace endpoints), `payouts.route` (choose
  each account's payee among attached payees), `payouts.read` (sales and payouts read-back),
  `usage.write` (Feature 039's routes), `trial.decide` (Feature 040's routes), and
  `events.read` (the workspace's event replay, which carries operator links, provider ids,
  team members and price breakdowns that `payouts.read` is not minted for). Every scope implies the read
  routes of the workspace's accounts and listings.
  The replay does not accept `payouts.read`: a credential holding `payouts.read` alone is refused (`403`)
  and must be minted with `events.read` — scopes are fixed at minting, so there is no in-place upgrade.
- **FR-012** (PRODUCT LAW D120) A credential is minted only in the console by the owner (FR-049), MUST carry no spend caps, and MUST NOT authenticate any buy-side route (bids, claims, checkout,
  activation), any `/v1/my/*` route, any staff route, or any credential, payee, membership or retirement
  route — each refused with a named error (`workspace_credential_not_accepted`, `console_only`).
- **FR-012a** On a **non-production** database, staff MAY mint one workspace credential
  with `ever-now-admin staging mint-credential --confirm-database <name> --workspace <id or handle> --name
  <name> --scopes <scopes>`: a test environment has no owner session, so FR-012's gate cannot be passed there
  and an integration could not be tested. The command MUST refuse a production database before it reads or
  writes anything, by the guard `seed-demo` uses (the database named must be the connection's own, and a name
  that reads as production is refused also when confirmed correctly). It writes the credential and its
  `credential.mint` audit row through the console route's own functions, with `staff` /
  `cli:staging mint-credential` as the actor; prints the token as the only line on stdout, once; refuses a
  second live credential under one name unless `--rotate`, which revokes the old one in the same transaction;
  and accepts nothing on the owner's behalf. The credential is an ordinary one: FR-012's closed routes stay
  closed to it. Proof: `crates/api/tests/staging.rs`, `crates/cli/tests/staging.rs`.
- **FR-013** A credential acts for its workspace only; every resource lookup is scoped by the credential's
  workspace and answers `404` for another workspace's id.
- **FR-014** Rotation is "mint a new one, then revoke the old one" in the console; revocation is immediate.
- **FR-015** Every request made with a credential updates `last_used_at` (coalesced at most once a minute)
  and is written to the workspace audit log (FR-050).

### D. The API surface (`/v1/seller-workspace`)

- **FR-016** The workspace is resolved from the credential, or — for a session — from the
  `Ever-Now-Workspace` header, defaulting to the person's only workspace (`400 workspace_required` when
  ambiguous).
- **FR-017** Routes (every write idempotent; every refusal in words; all in `/v1/openapi.json`):

| Method and path | Scope | Effect |
|---|---|---|
| `GET /` | any | the workspace: name, accounts count, attached payees (label, entity, kind, KYC state), the caller's scopes |
| `GET /accounts?cursor=` · `GET /accounts/{id}` | any | workspace-owned accounts with handle, kind, paused, deactivated, payee, profile and listing versions |
| `POST /accounts` | `accounts.write` | `{handle, kind, display_name, idempotency_key}` → `201` account; idempotent on `(workspace, handle)` (FR-019) |
| `PATCH /accounts/{id}` | `accounts.write` | `{paused?, deactivated?}` |
| `PUT /accounts/{id}/payee` | `payouts.route` | `{payee_id}` among attached payees (FR-033) |
| `PUT /accounts/{id}/profile` · `GET` | `listing.write` · any | the profile body of `PUT /v1/my/profile` plus Features 030 / 031 fields and the private `access_*`; same store, same screening |
| `PUT /accounts/{id}/listing` · `GET` | `listing.write` · any | the listing body of `PUT /v1/sellers/{seller}/listing` (`block_minutes`, `floor_minor`, `currency`, `lead_minutes`, `escrow`) plus `paused`, `concurrency`, `start_rule`; Feature 037 fields once Feature 037 is approved |
| `PUT /accounts/{id}/availability` · `GET` | `availability.write` · any | operator windows for the next 14 days (FR-041) |
| `GET/POST /webhooks` · `POST /webhooks/{id}/disable` | `webhooks.write` | workspace endpoints; secret shown once |
| `GET /events?after=` | `events.read` or `webhooks.write` (a person: any member) | the workspace's replay (Feature 033 FR-020); `slot.contact_exchange_ready.buyer_handle` is null for a caller who may not see the buyer's contact and holds no `webhooks.write` |
| `GET /slots?since=` · `GET /slots/{id}` | `payouts.read` | the sales read-back (FR-044) |
| `GET /payouts?since=` | `payouts.read` | transfers to workspace payees with lines (FR-045) |
| `…/trial-applications…` | `trial.decide` | defined by Feature 040 |
| `POST /usage-reports` (and reads) | `usage.write` | defined by Feature 039 |

- **FR-018** Request bodies MUST reject unknown fields (`422`), as the console routes do; a field owned by an
  unapproved spec (Feature 037, Feature 040, Feature 039) is an unknown field until that spec ships.
- **FR-019** `POST /accounts` MUST be idempotent on `(workspace_id, handle)`: the same body returns the same
  response (`200` on replay); a different `kind` returns `409 seller_kind_mismatch`; a different
  `display_name` is applied as a profile write (it is not identity). `idempotency_key` is stored and a reuse
  with a different handle is `409 idempotency_mismatch`.
- **FR-020** `PUT` routes MUST accept an optional `If-Match: <version>` and answer `412 version_mismatch`
  when the stored version differs; a `PUT` that changes nothing changes no version and emits no event.
- **FR-021** Rate limits per workspace (configuration, safe defaults): account creation 60 per minute, at
  most 1,000 accounts per workspace; other writes 600 per minute; `429` with `Retry-After`.
- **FR-022** Every action exists once in the action layer and is exposed on the console (session) and the
  API (credential). MCP today carries public read tools only (`get_profile`, `get_tag_ranking`,
  `search_tags`, `get_current_auction`, `get_platform_stats`, `get_share_kit`, `get_sellers` in `crates/api/src/mcp.rs`)
  and no seller write; this feature adds no MCP write tool and leaves MCP exposure of workspace actions to
  spec 011's action authority (constitution IX, OP-034-11). The assistant performs none of them (D108's
  closed list does not include them).

### E. Writes land where the console's land

- **FR-023** Profile and listing writes MUST call the same store functions as `PUT /v1/my/profile` and
  `PUT /v1/sellers/{seller}/listing`, including the round-freeze refusal (`409` naming the open round,
  spec 017 FR-027), the $5 minimum sale (D55), the screen (D85) and the write-once kind.
- **FR-024** Every committed listing change emits Feature 033's `listing.updated` with `source:
  workspace_api` or `console`; profile changes bump the card `version` as today.
- **FR-025** The console MUST show every workspace account's profile, listing, availability, payee, sales
  and payouts, and MUST be able to change everything the credential can (the console overrides; the next
  pull returns the console's values).

### F. Payees and payout routing (PRODUCT LAW D120)

- **FR-026** (PROPOSED) The payments-stripe plugin MUST keep one KYC row per connected account
  (`p_payments_stripe.payee`, `UNIQUE (entity, connected_account)` kept) and add
  `payee_grant (entity, connected_account, workspace_id, kind CHECK (kind IN ('own','seller_of_record')),
  granted_by, granted_at, revoked_at)` and `account_payout (entity, account_id PRIMARY KEY with entity,
  connected_account, set_by, set_at)`.
- **FR-027** A workspace's **own** payee is onboarded by its owner through the existing Express onboarding
  (`POST /v1/my/payouts/onboard` generalised to a workspace), with a code if enrolled. The KYC row is
  held by the owner's account.
- **FR-028** A **seller-of-record** payee (hosted Ever Ops) is registered once by staff holding a new
  capability `payee.register` (second factor, audited — a D82 vocabulary addition, PROPOSED) and can then
  be attached by any workspace owner in the console, with the seller-of-record terms shown at attachment.
- **FR-029** Transfers MUST resolve the destination as: the account's `account_payout` row when present,
  else the account's own payee row (today's behaviour, unchanged for personal sellers).
- **FR-030** `account_for_payee` (the `account.updated` webhook path) MUST resolve to the KYC row of the
  connected account and apply its state to every account routed to it.
- **FR-031** Tier, guard and refusal-window timing stay per **selling account** (D3, D91, D92); only the
  destination is shared.
- **FR-032** Every transfer row keeps its `platform_entity` (D66); a seller-of-record payee is attachable
  only under the entity it was onboarded with.
- **FR-033** An account's payee may be set only to a payee granted to its workspace (`422
  payee_not_attached`); revoking a grant is refused while an account is routed to it.

### G. Webhooks

- **FR-034** `p_webhooks.endpoint` MUST gain `workspace_id TEXT NULL` with `CHECK ((account_id IS NULL) <>
  (workspace_id IS NULL))` (exactly one owner); `account_id` becomes nullable. Workspace endpoints are
  registered through `/v1/seller-workspace/webhooks` (credential with `webhooks.write`, or an owner/admin
  session); account endpoints are unchanged.
- **FR-035** Ever Ops registers `https://ops-hooks.ever.co/v1/webhooks/ever-now/{workspace_id}` (D120) for a
  hosted instance, or its own host for a self-hosted one; the URL rules are today's (`https`, loopback
  `http` in tests).
- **FR-036** Topic routing for workspace endpoints is Feature 033 FR-018.

### H. Operator windows and the scheduled start (PRODUCT LAW D123)

- **FR-037** (PROPOSED) The auction plugin MUST add `p_auction.operator_slot (seller, start_at, end_at,
  capacity INT CHECK (capacity > 0), booked INT NOT NULL DEFAULT 0 CHECK (booked BETWEEN 0 AND capacity),
  source CHECK (source IN ('workspace_api','console')), PRIMARY KEY (seller, start_at))` with no
  overlapping windows per seller, and `p_auction.operator_hold (id, seller, start_at, holder_kind CHECK
  (holder_kind IN ('checkout','round','slot')), holder_id, state CHECK (state IN
  ('held','booked','released')), created_at)`.
- **FR-038** The listing MUST gain `start_rule TEXT NOT NULL DEFAULT 'queue' CHECK (start_rule IN
  ('queue','operator_slots'))`. `queue` is today's rule, byte for byte. The rule is a listing attribute set
  by the seller — never derived from `kind`, `managed_by` or a badge (D50 §1;
  `tools/check-kind-not-ranked.mjs` covers `crates/plugins/auction`).
- **FR-039** Under `operator_slots`, the start is the first instant `t ≥ max(now_or_close + lead,
  queue_until)` inside a window with free capacity (`t = max(that instant, window.start_at)`, `t <
  window.end_at`); a window's capacity counts sales that **start** in it. The serial queue is kept:
  `queue_until` still advances by the block (parallel sales up to `concurrency` are Feature 037's).
- **FR-040** Holds: a buy-now checkout holds capacity in the transaction that creates the intent and
  releases it when the intent expires or fails; an auction round holds the window of the start it displays
  from open to close or lapse (the round owns its terms, spec 017 FR-027); a sale converts its hold to
  `booked`; a cancellation before start (D74 2.10) releases it. Two concurrent holders can never exceed
  capacity (row lock on the window).
- **FR-041** `PUT /accounts/{id}/availability` MUST replace the windows in `[now, now + 14 days)` with the
  pushed set (`{start, end, capacity}`, at most 500 windows, each 15 minutes to 24 hours long, aligned to
  the minute), keeping every booked or held capacity: a pushed window that would drop below its booked
  plus held count keeps that count and is reported in `conflicts[]`. The console offers the same editor to
  sellers without Ever Ops.
- **FR-042** The profile, the buy panel and the checkout MUST show the next start ("Starts: <date and
  time in the buyer's zone>") before payment; with no free window in 14 days, buying is disabled with that
  sentence and no round opens; the profile stays listed. The value is live (it patches on
  `listing.updated`, D64).
- **FR-043** `time.slot_won` carries the committed start as `scheduled_start` with `starts_kind:
  operator_slot` (Feature 033); `queue` profiles carry `auction_slot` (auction) or the queue start.

### I. Sales and payouts read-back

- **FR-044** `GET /slots?since=<cursor>` MUST page the workspace's sales in commit order (cursor = the
  sale's outbox id), each `{slot_id, sale, sale_type, seller_handle, buyer, buyer_handle | null, slot
  {start, end}, scheduled_start, amount_minor, buyer_fee_minor, charged_minor, currency, escrow,
  release_state, refunds[], contact_exchanged_at | null}`; `GET /slots/{id}` adds `buyer_contact {email,
  handle | null}` **only** when `contact_exchanged_at` is set (D86), and Feature 039's pool and settlement fields
  when that spec exists.
- **FR-045** `GET /payouts?since=` MUST list transfers to the workspace's payees with the lines of Feature
  033's `payout.paid`, reconciling to the ledger to the cent.

### J. Console, notifications, relay

- **FR-046** Seller-side notifications for a workspace-owned account (sold, block ended, contact exchange,
  refusal, dispute, payout) MUST go to the workspace's owner and admins, each mail naming the account; the
  console shows the same facts live (D64).
- **FR-047** Relay threads (D86 §2) and refusal appeals (D76, D78) of a workspace-owned account are handled
  by owners and admins in the console, acting as the account; no API route is added for them.
- **FR-048** The console MUST offer: the accounts list with filters (kind, paused, payee), per-account
  editors (profile, members, badges, listing, availability, payee), payees, credentials, webhooks,
  members and roles, the audit log, sales and payouts.

### K. Audit and security

- **FR-049** Owner-only actions (mint or revoke a credential, attach or detach a payee, change membership or
  roles, transfer ownership, retire a handle) MUST require the owner's TOTP code once enrolled. Enrolment
  is optional for non-staff owners. A missing deployment key cannot bypass an enrolled factor. Staff
  capability holders still require a confirmed factor (D97 §1).
- **FR-050** (PROPOSED) A `workspace_audit (id, workspace_id, actor_kind CHECK (actor_kind IN
  ('session','credential','staff')), actor_id, action, target, detail JSONB, at)` row MUST be written in the
  transaction of every workspace write; owners and admins read it in the console.
- **FR-051** Staff `account.suspend` MUST be able to suspend a whole workspace (credentials refused, new
  sales closed, reads kept), audited as today (D82 §3).

### L. Legal and terms

- **FR-052** The seller terms (spec 012 drafts) MUST gain a workspace clause — the owner contracts for every
  account the workspace holds, and the seller-of-record clause for hosted Ever Ops payees; drafted now,
  counsel later (D112). Real money on a workspace waits for whatever gate real money waits for today (D81).

## Key entities

| Entity | Home | Key fields |
|---|---|---|
| Workspace | core | id, name, owner, entity, terms acceptance, suspension |
| Workspace member | core | workspace, account (a person), role |
| Workspace-owned account | core `account` | `workspace_id` set, `email` NULL, one handle |
| Workspace credential | core | name, hash, prefix, scopes, creator, last used, revoked |
| Workspace audit row | core | actor, action, target, detail |
| Payee grant | payments-stripe plugin | connected account × workspace, own / seller of record |
| Account payout | payments-stripe plugin | account → connected account |
| Operator window | auction plugin | seller, window, capacity, booked, source |
| Operator hold | auction plugin | holder (checkout / round / slot), state |
| Workspace endpoint | webhooks plugin | `workspace_id` instead of `account_id` |

## Success criteria

- **SC-001** One credential creates ≥ 30 accounts idempotently (two runs, empty diff); the accounts have
  no e-mail and cannot sign in; the owner sees all of them.
- **SC-002** The credential cannot mint a credential, bid, claim or check out (each refused; the same call
  by a session succeeds as the control).
- **SC-003** Zero cross-workspace reads or writes in the tenancy suite (dirty control fails).
- **SC-004** Prices written by API and by console agree on every surface; after a console edit the pull
  returns the console's values.
- **SC-005** Two concurrent checkouts against capacity 1 never share a start (race test, 100 iterations).
- **SC-006** Payouts of 30 accounts reach the one attached connected account on Stripe TEST; an unattached
  one is refused.
- **SC-007** The full seller E2E (list → sell → contact exchange → end → payout) passes on a
  workspace-owned account, and the mail outbox holds no row without an address.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | 30 accounts created twice; second run is a no-op (row diff empty) | A run that changes one `kind` gets `409` and the diff is still empty |
| A2 | Workspace account cannot get a magic link or a session | The owner's own account can |
| A3 | Credential refused on mint / bid / claim / checkout / payee attach / membership | Same calls by an owner session (or a buyer, for the buy side) succeed |
| A4 | Workspace A cannot read or write B (`404`) | Dirty resolver ignoring the workspace makes the suite fail |
| A5 | API price = console price on profile, board, checkout, pull | A console edit followed by a stale `If-Match` → `412` |
| A6 | Operated checkout shows and commits the next free window; two racers get different starts | `start_rule = queue` profile behaves exactly as today |
| A7 | 30 accounts' transfers land in one connected account | Unattached payee → `422`, no write |
| A8 | Read-back has no buyer contact before the exchange, has it after | The same read on a non-workspace sale via a foreign credential → `404` |
| A9 | Enrolled owner without a code → `403` | Unenrolled non-staff owner or fresh valid code → success |
| A10 | Push cutting a booked window keeps the booking and reports a conflict | A push on an unbooked window replaces it |
| A11 | Seller mails for a workspace account reach owner and admins | A personal seller's mail still goes to their own address |

All on real Postgres; money paths with ledger, idempotency and concurrency tests (constitution VII).

## Plugin surface

- **Core** (`crates/db/migrations`, `crates/auth`): workspace, membership, credential, audit, the account
  e-mail change, second factor on the public site, credential authentication.
- **API composition** (`crates/api`): `/v1/seller-workspace/*`, console routes, refusals, OpenAPI, MCP tools.
- **Profiles plugin**: unchanged store functions, called from new routes.
- **Auction plugin**: `start_rule`, operator windows and holds, the start computation.
- **Payments-stripe plugin**: payee grants, account payout routing, generalised onboarding.
- **Webhooks plugin**: workspace endpoints.
- **Notify plugin**: recipients for workspace-owned accounts.
- **Web** (`apps/web`): the workspace console; "Starts:" on profile, buy panel and checkout.
- No plugin depends on another; the auction plugin learns nothing about workspaces.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-034-1 | **D120** — workspace credentials override D96 §2 / the `console_only` list; e-mail-less accounts; one payee for many accounts | **Taken (D120):** As specified (FR-005, FR-012, FR-026–FR-033) |
| OP-034-2 | **D123** — operator windows gate the start and are booked | **Taken (D120):** As specified, only for `start_rule = operator_slots` |
| OP-034-3 | **D120** — the hosted Ever Ops payee's legal entity (default Ever Co. LTD; Ever Now's launch merchant of record is Ever Technologies LTD, D66) | **Taken (D120):** The seller-of-record payee is registered under the entity it is onboarded with; a payee is attachable only under that entity (FR-032) |
| OP-034-4 | How hosted Ever Ops receives a provider's credential | The provider mints it in the console and pastes it into Ever Ops's "List on Ever Now" wizard; a delegated-grant flow is later |
| OP-034-5 | Does D93's first-purchase activation apply to a workspace owner? | No: a workspace buys nothing; its payee's Express KYC is the check for receiving money |
| OP-034-6 | Moving an existing personal seller account into a workspace | Not at launch |
| OP-034-7 | Second factor for workspace owners | Optional enrolment, enforced once enabled (FR-049) |
| OP-034-8 | Limits | 1,000 accounts per workspace; 60 account creations per minute |
| OP-034-9 | New staff capability `payee.register` | Added (FR-028) |
| OP-034-10 | Horizon of operator windows | 14 days |
| OP-034-11 | Workspace actions as MCP tools (constitution IX) | Not in this feature; MCP has no seller write today, and spec 011 owns action authority |

## Payee routing on the direct pipe (Ever Pay)

Ever Now prefers the **direct** model: money goes to the providers' own Stripe accounts
and Ever keeps only its fees. Ever Pay runs on its own Stripe account (direct charges on Standard accounts),
and workspace routing is built on the Ever Pay rail.

- **FR-026a** The payments-ever-pay plugin MUST keep FR-026's three tables in its own schema
  (`p_payments_ever_pay.payee_grant`, `seller_of_record`, `account_payout`), keyed by the Ever Pay payee
  party (`pye_…`) instead of a connected account, each with a foreign key to that party in role `payee`.
- **FR-029a** On the direct pipe a route moves **whose own connected account a sale is charged on**: a
  sale's Ever Pay flow MUST be opened on the payee the seller's workspace routed the seller to when a route
  is set, else on the seller's own payee (personal sellers unchanged). For a company workspace that is the
  company's own Stripe account; Ever holds no money either way (Ever Pay's `stripe_direct` posture).
- **FR-029b** Onboarding is never routed: connecting a payee always connects the account's **own** payee.
- **FR-029c** On the direct pipe the money moves **at capture**; the later transfer only reports it. A transfer
  whose seller was rerouted after the capture MUST be reported on the payee the flow was charged on, not refused,
  provided that payee was the seller account's own or one its workspace was ever granted (a revoked grant still
  counts); a flow on any other payee is still refused. (Without it a reroute
  between capture and transfer would fail the transfer permanently.)
- FR-027, FR-028, FR-030 to FR-033 apply as written; the workspace console, the staff take-over and the
  roster read the routes through the same `CheckoutBackend` methods on either rail.
- **Not in this section:** a per-seller choice between the direct and an Ever-held model. It needs its own spec: the held model is Ever Pay's `BALANCE_PIPES`, which is off.

## Design choices

1. **A new scope `payouts.route`** separates choosing an account's payee from creating accounts
   (least privilege for the one write that moves money's destination).
2. **Trial decisions and usage reports are scopes here, routes elsewhere**: Feature 040 and Feature 039 own
   the routes.
3. **Listings and prices are not in the `console_only` set**: an account API key writes a listing (`PUT /v1/sellers/{seller}/listing` resolves keys through
   `request_account`). What a key cannot touch is the profile (incl. the seller declaration), payout
   destinations, webhooks, key management, avatar, link verification and handle claims.
4. **"Deactivate" is reversible here; retiring a handle is console-only.** Handle retirement
   (`20260913120000_handle_retirement.sql`) is irreversible (D88), so no bearer token can reach it.
5. **Hosted Ever Ops's payee is a staff-registered seller-of-record payee attachable to many workspaces**,
   because each provider has its own workspace (D120 registers one Ever Ops endpoint per `workspace_id`), which
   a payee with one connected account per workspace could not express.
6. **The serial queue is kept under operator windows**; whether fixed-price sales run in parallel up to free
   capacity belongs to Feature 037, which owns fixed-price sales.

## Assumptions and dependencies

- No feature dependency; this feature is the gate for Ever Ops's account, sync, slot and billing work.
  Payouts to hosted Ever Ops need an Ever Ops connected account on the Stripe Connect rail.
- Builds after or beside Features 030, 031, 033 for the fields and events they own; the workspace parts do
  not wait for them.

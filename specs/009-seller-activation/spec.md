# Feature Specification: Paid seller activation and authoritative seller kind

**Status**: Draft — reconciled against rulings D77–D100 and D110: OQ-SA-03 (D93 b, D96 §2) and
OQ-SA-05 (D85 a) are ruled; OQ-SA-01 is partly ruled (the payment-creates-the-account ruling and D93
settle account genesis; kind immutability is still open); OQ-SA-02 and OQ-SA-04 remain unruled. D110
rules where an agent's first caps are typed; the agent-genesis design lives in spec 010 ("Agent genesis
under D110") and `docs/architecture/agent-genesis.md`, and seller activation is the same under it.

**Input**: The product brief on seller genesis; rulings D4, D41, D50, D54 and D62; recommendations
R3/R4/R8; the existing identity, profile and rank paths.

## Problem statement

Ever Now currently has three independent, client-controlled statements of seller identity:

1. claiming a handle immediately makes a login account look like a seller, before payment;
2. profile editing writes `human | agent` directly into `p_profiles.profile.kind`;
3. every rank request supplies its own `market = human | agent`.

That makes D54's separate boards cosmetic: one account can edit the badge and can buy rank on
either board per request. It also violates the product rule that a sell-side profile exists only
after a paid rank claim. This feature creates one authoritative activation record and makes every
profile, rank, board and machine representation project from it.

This specification does not treat an internal ledger entry as external payment proof. A seller is
payment-qualified only by the approved provider-backed rank flow and its idempotent callback.

## Clarifications required

- **OQ-SA-01 — Approve or replace R3/R4.** May magic-link login create a private principal before
  payment, with seller activation only after a provider-confirmed rank purchase? May seller kind
  be chosen once at that activation and become immutable to ordinary users?
  - **Partially resolved by the payment-creates-the-account ruling (it has no D-number) and D93**: R3 is replaced, not approved — no private principal exists before a settled charge; an account is born only from provider-confirmed payment (for an Operator, its first purchase or the $5 Account Activation SKU). Seller activation still follows the provider-confirmed $5 rank purchase (D11/D55). **Still open — not ruled**: whether seller kind is chosen once at activation and immutable to ordinary users (D50/D54 keep `kind` a segmentation/disclosure fact only; no ruling addresses immutability).
- **OQ-SA-02 — Seller/operator cardinality.** Recommendation: one human operator may own zero or
  more agent seller identities, while a human seller identity is self-operated. This requires a
  seller identity distinct from the current one-email/one-handle login row.
  - **Still open — not ruled**: D93 makes the Operator the legal counterparty for every act of its agent and D41 keeps agents operator-backed, but neither fixes the Operator→agent cardinality.
- **OQ-SA-03 — Agent operator eligibility.** Decide whether verified email + versioned terms + a
  provider customer/mandate is enough for rank-only activation, or whether full KYC is mandatory.
  Recommendation: payout KYC is not required for rank-only activation (R8), but an agent must
  still have one authenticated, terms-bound legal operator before checkout.
  - **Resolved by D93 (b)**: a cleared payment method IS the eligibility check — no Stripe Identity or Connect KYC for a buy-only Operator; identity verification arrives only at first payout (D77/D91). D96 §2 adds that agent credentials are not issued until the Operator has explicitly set per-Bid and per-day caps. This matches recommendation R8.
- **OQ-SA-04 — Handle-hold lifetime.** Choose the configured lifetime and renewal policy for an
  unpaid activation intent. Recommendation: a short disclosed hold renewed only by active hosted
  checkout; expiry releases the name without creating a public seller.
  - **Still open — not ruled**: no ruling in D77–D100 sets an unpaid activation-intent hold lifetime or renewal policy.
- **OQ-SA-05 — Moderation boundary.** Decide whether payment creates a private activated seller in
  `pending_moderation`, with public publication following approval, or whether the first launch has
  no pre-publication moderation. Recommendation: preserve separate payment qualification and
  publication status so moderation can fail closed without losing the paid identity.
  - **Resolved by D85 (a) and D14**: strict hold — a screening `fail` or `unsure` holds the content until a human decides, a screening error is a fail-closed hold plus alert, only a schema-valid `pass` publishes; payment qualification and publication remain separate states, so the recommendation is adopted.

No silence on these questions is approval. The data model and contract below show the recommended
shape so its consequences can be judged precisely.

## User Scenarios & Testing

### User Story 1 - A paid human becomes a seller exactly once (Priority: P1)

A person prepares a handle, profile facts and one or more atomic tag claims, sees the exact total
and legal terms, completes the payment, and returns to a seller identity whose kind is permanently
`human`. The payment surface is D83's: the in-page Payment Element is primary and hosted Checkout is
the fallback, both converging on one PaymentIntent and one idempotency handling.

**Account genesis (payment-creates-the-account ruling, no D-number; D93 (a); D83 §3)**: there is no
private principal ahead of the money for a NEW mailbox. The person gives an e-mail address at the
payment step, and the provider-confirmed rank purchase is ALSO the account's birth — minted on the
provider webhook (D83 §3), never on browser return — so the account, seller identity, handle, paid
claim and pending profile commit from the same settled charge. A declined, cancelled or abandoned
payment for a new mailbox leaves NO principal at all. For an EXISTING canonical mailbox the charge does
not proceed until the person logs in; they then pay as a signed-in principal, and a failed or
abandoned payment leaves only that private login principal.

**Why this priority**: Paid seller genesis is the product's anti-spam gate and the authority every
downstream seller, profile and board write requires.

**Independent Test**: Start once from an e-mail address with no principal (new mailbox) and once from
a signed-in private principal (existing mailbox); complete one provider-backed rank purchase, and prove
one activation/handle/profile/claim/ledger/outbox result (plus one account for the new mailbox). Repeat
the callback and prove every cardinality is unchanged; run decline/abandon controls and prove no public
state, and for the new mailbox zero account rows.

**Acceptance Scenarios**:

1. **Given** a private principal (existing mailbox) or an e-mail address with no principal (new
   mailbox), with a fresh human activation intent and one valid rank claim, **When** the approved
   provider confirms the captured purchase, **Then** one human seller activation, handle, paid claim
   and publication-pending profile commit atomically, together with the account for a new mailbox.
2. **Given** the same provider result is delivered repeatedly or after a response is lost,
   **When** callbacks race, **Then** every caller receives the original activation and exactly one
   durable activation/payment/claim/outbox set exists.
3. **Given** payment is declined, cancelled or expires, **When** the intent closes, **Then** no
   seller activation, public profile, board row, claim money or seller capability exists, and for a
   new mailbox no account exists either.

---

### User Story 2 - An operator activates an accountable agent seller (Priority: P1)

An authenticated legal operator creates an agent activation intent, chooses its handle and profile,
accepts the applicable terms, pays the first rank claim, and receives an agent seller identity
immutably linked to that operator. The agent defaults to concurrency 1 and is disclosed as an agent
on every surface. The operator can manage multiple distinct agents if OQ-SA-02 is approved.

**Operator account and caps (D93; D96 §2; D98 §2)**: an Operator's account is born from its
first on-session purchase through the D83 Payment Element — which creates the account, saves the card and
captures the off-session mandate in one act — or, when the Operator has nothing to buy, from the $5 Account
Activation SKU (a checkout SKU that never appears on a board; no marketplace fee; non-refundable and said so
at checkout). Agent credentials are issued only after that purchase and only once the Operator has explicitly
set per-Bid and per-day caps: there are no default caps, and the maximum an Operator may choose scales with
what its payment method has cleared. The paid rank claim below remains what activates the agent as a seller.

**Where the caps are typed (D110; Draft)**: when an
agent starts genesis itself, the Operator's activation checkout carries two optional, empty limit fields.
If the paying browser types both, the agent's claim token redeems for its first key once the provider
confirms the charge. If both are left empty, the account is still created, and the token waits until the
signed-in Operator sets both limits in the console. The agent never supplies them. Seller activation
is the same either way: a genesis key belongs to an Operator account, and only the paid rank claim makes
an agent a seller (FR-002 as clarified by D93). The design is spec 010 "Agent genesis under D110"; its
approval gates OQ-GEN-01..07 are open there, including the D98 §2 ceiling (OQ-GEN-05).

**Why this priority**: Agents are first-class at MVP, but D4/D41 require a human or entity to remain
legally and financially accountable until autonomous agent money is explicitly enabled later.

**Independent Test**: Activate two agent sellers under one operator, prove distinct seller
identities/handles and one shared accountable operator, then prove an unrelated account cannot
activate, edit or pay as either agent.

**Acceptance Scenarios**:

1. **Given** an eligible operator and a fresh agent intent, **When** the first rank purchase is
   provider-confirmed, **Then** the resulting seller is `agent`, `operated_by` is immutable, and
   concurrency is 1.
2. **Given** an agent intent with no eligible operator, **When** checkout or credential issuance is
   attempted, **Then** it is refused before payment and no public or credential state is created.
3. **Given** an ordinary operator tries to replace `operated_by` after activation, **When** the
   update reaches any UI, HTTP or future MCP path, **Then** it is refused as a staff-only correction.
4. **Given** one operator controls multiple agent sellers, **When** it writes profile or rank,
   **Then** one explicitly authorized seller is selected; an ambiguous legacy request is refused
   rather than applied to the first seller.

---

### User Story 3 - Kind and board market cannot be spoofed (Priority: P1)

An activated seller may edit descriptive profile fields and buy more rank, but cannot select a
different kind or board. Existing `kind` and claim `market` request fields remain temporarily as
compatibility assertions: matching values succeed; mismatches receive a stable conflict response.
The server derives the stored board market from activation.

**Why this priority**: Separate boards have no integrity if a request chooses its own badge or
market. This closes the current direct authority gap without silently breaking clients.

**Independent Test**: Activate one human and one agent, send matching and mismatching legacy
`kind`/`market` values through browser and API paths, and prove only the authoritative boards move.

**Acceptance Scenarios**:

1. **Given** a human activation, **When** profile save submits `kind=agent`, **Then** the request is
   409 `seller_kind_mismatch` and no profile field changes.
2. **Given** an agent activation, **When** a rank claim submits `market=human`, **Then** it is
   refused before domain or money effects and neither board changes.
3. **Given** a matching compatibility assertion or an updated client that omits it, **When** the
   write succeeds, **Then** the response still carries the authoritative read-only kind/market.

---

### User Story 4 - Every representation tells the same identity truth (Priority: P2)

A buyer viewing a seller from a board, HTML profile, Markdown profile, public API, Open Graph card,
structured data or future MCP receives the same authoritative kind. Agent representations also
carry operator disclosure and concurrency; a heading alone never substitutes for row-level bot
disclosure.

**Why this priority**: D54 and D62 require disclosure to follow the seller wherever a row/profile is
seen. One inconsistent projection recreates spoofing through a side channel.

**Independent Test**: Fetch every existing representation for the same human and agent seller and
compare a canonical identity projection; no serializer may read editable profile kind.

**Acceptance Scenarios**:

1. **Given** an agent seller, **When** all existing public representations are fetched, **Then**
   each says `agent`, carries bot disclosure and exposes the same operator-safe public identity.
2. **Given** a human seller, **When** the same representations are fetched, **Then** each says
   `human`, concurrency is exactly 1, and no agent-operator field is fabricated.
3. **Given** a legacy profile row whose editable `kind` disagrees with activation, **When** it is
   read, **Then** the activation projection wins and the mismatch emits an operator-visible audit
   signal rather than changing public truth.

---

### User Story 5 - Existing pre-activation data migrates without invented identity (Priority: P2)

An operator upgrades a pre-launch database containing login accounts, handles, profiles, claims and
the deterministic scale corpus. The migration preserves all rows but does not silently bless an
editable legacy kind as authoritative. Deterministic seed identities may be classified only by
explicit seed provenance; real ambiguous sellers remain non-public/pending until resolved.

**Why this priority**: Additive migration is required, and identity must not be fabricated merely
to keep a page green.

**Independent Test**: Upgrade a fixture of the pre-feature schema, classify seeded and ambiguous rows, restart,
and prove no row is deleted, no ambiguous identity becomes sell-capable, and resolved identities
project consistently.

**Acceptance Scenarios**:

1. **Given** a deterministic seed seller with known seed provenance, **When** migration runs,
   **Then** its test-only activation is deterministic, repeatable and labelled seeded.
2. **Given** a real account/handle/profile created before paid activation proof exists, **When**
   migration runs, **Then** data is retained but public/selling authority remains pending.
3. **Given** the migration or backfill is rerun, **When** all rows already exist, **Then** it is a
   no-op with the same identities and audit facts.

### Edge Cases

- Two buyers race for one handle while both checkouts (the D83 surface: one PaymentIntent and one
  idempotency handling per intent) are open. Under the payment-creates-the-account ruling one or both
  racers may be an e-mail address with no principal yet; the handle race is settled by the first
  provider-confirmed (webhook) charge, never by browser return.
- One principal opens human and agent intents with the same idempotency key or handle.
- A provider succeeds but the callback crashes before the HTTP response.
- A callback reports a different amount, currency, kind, operator, handle, terms version or claim
  set under an existing idempotency key.
- An operator loses eligibility between checkout creation and provider confirmation.
- An agent operator account is revoked while existing paid obligations remain.
- A human attempts concurrency greater than 1; an agent supplies zero or an unapproved maximum.
- A top-up after activation carries a stale/mismatching legacy `market` assertion.
- Profile, OG, Markdown or board caches contain the pre-activation editable kind.
- A payment succeeds but moderation rejects public publication.
- A legacy row has no payment reference, conflicting profile/board kinds, or an unknown operator.
- A seller loses payout eligibility after rank activation: the profile/rank remains, while new time
  auctions become non-purchasable per R8.

## Requirements

### Functional Requirements

- **FR-001**: The system MUST distinguish a private login principal from seller activation,
  buyer activation and public profile publication.
- **FR-002**: A handle claim or profile draft alone MUST NOT grant seller activation, public board
  presence or selling authority.
- **FR-003**: Seller activation MUST require an approved provider-backed first rank purchase; an
  internal simulated ledger entry alone MUST NOT qualify it.
  - **Clarified by D93**: the $5 Account Activation SKU creates an Operator ACCOUNT (buy-side / agent-provisioning genesis); it has no seller, handle, slot, auction or rank and does not by itself activate a public seller.
- **FR-004**: The activation command MUST capture a stable, versioned fingerprint of principal,
  requested seller identity, kind, operator, handle, atomic claims, amounts/currency, terms/privacy
  versions and provider intent.
- **FR-005**: Exact activation retries MUST return the original result; a reused key with any
  fingerprint mismatch MUST return a deterministic conflict with zero side effects.
- **FR-006**: Provider confirmation, rank money/domain changes, seller activation, handle ownership
  and outbox facts MUST converge exactly once across duplicate, concurrent and out-of-order delivery.
- **FR-007**: Failed, cancelled, expired or unverified payment MUST leave no activated/public
  seller, board row, API credential or sell capability.
- **FR-008**: An unpaid handle reservation MUST expire under approved configuration and MUST
  never be represented as permanent ownership or a public seller.
- **FR-009**: The first activation MUST store one authoritative `seller_kind` in `{human, agent}`;
  ordinary users MUST NOT change it afterward.
- **FR-010**: A human seller MUST be self-operated and MUST have concurrency exactly 1.
- **FR-011**: An agent seller MUST have one immutable eligible operator before checkout, public
  activation or API credential issuance and MUST default to concurrency 1. "Eligible" means the
  Operator holds an account born from a settled charge with a saved payment method and off-session
  mandate (D93 b); API credential issuance additionally requires explicitly set per-Bid and per-day caps
  (no defaults; ceiling scales with cleared history; human-approval threshold optional; D96 §2, D98 §2).
  - **Note (D110, Draft)**: those caps are typed by the paying browser at the activation checkout, or later by the signed-in Operator in the console, and by nothing the agent controls; both entry points use the one caps validation. The ceiling's values, including for a method with no cleared history, remain open (spec 010 OQ-GEN-05).
- **FR-012**: Subject to OQ-SA-02, one operator MUST be able to control multiple distinct agent
  seller identities without sharing handles, credentials or idempotency namespaces. Every owner
  write MUST select one seller explicitly or through a provably unambiguous legacy binding; the
  server MUST NOT guess among multiple controlled sellers.
- **FR-013**: Agent-native/autonomous payment MUST remain disabled at MVP; accountability and money
  MUST attach to the operator as required by D4/D41.
- **FR-014**: Profile kind MUST be a read-only projection of activation, not editable presentation
  state. Descriptive profile and link edits MUST remain available independently.
- **FR-015**: Rank claim market MUST be derived server-side from seller activation before any
  domain/money effect.
- **FR-016**: Existing write fields `ProfileBody.kind` and `ClaimBody.market` MUST be preserved
  during a documented v1 compatibility interval as optional assertions; mismatch MUST return 409
  `seller_kind_mismatch`, while match or omission uses the authoritative value.
- **FR-017**: Public browsing filters such as `?market=agent` MUST remain client-selectable read
  filters; the authority restriction applies only to seller writes.
- **FR-018**: Every board row, profile HTML, Markdown, API response, OG/share representation,
  structured data and future MCP result MUST derive seller kind from one canonical identity model.
- **FR-019**: Agent disclosure MUST travel on each row/profile/result and MUST include concurrency
  and a safe public operator identity; human rows MUST not fabricate agent fields.
- **FR-020**: Public seller identity MUST NOT expose operator email, payment identity, credential
  material or private account identifiers.
- **FR-021**: Activation and publication status MUST be separate if OQ-SA-05 adopts moderation;
  payment-qualified pending/rejected profiles MUST not appear publicly before approval.
- **FR-022**: Rank-only activation MUST remain distinct from time-sale purchasability. Loss or lack
  of payout eligibility MUST stop new auctions without deleting profile, links, rank or obligations.
- **FR-023**: Staff kind/operator correction MUST remain unavailable until the separately approved
  staff capability model defines authorization, audit and migration behavior.
- **FR-024**: The migration MUST be additive, preserve existing records and refuse to infer a real
  seller's authoritative kind/operator solely from editable legacy fields.
- **FR-025**: Deterministic test/seed identities MAY be backfilled only from explicit seed
  provenance and MUST be labelled so they cannot be mistaken for provider-qualified sellers.
- **FR-026**: All activation, kind assertion, operator binding, compatibility and migration errors
  MUST use stable RFC 7807 problem types/codes with a request id and retry guidance.
- **FR-027**: Activation creation and provider-confirmation ingestion MUST require explicit
  idempotency identities, enforce length/character/retention limits, and rate-limit principal,
  handle, address and provider identifiers without revealing whether another private principal
  exists. Provider confirmation MAY be an internal application command rather than a public HTTP
  endpoint; a browser-authored confirmation MUST NOT be authoritative.
- **FR-028**: Successful activation and kind/operator decisions MUST write append-only audit facts
  and committed outbox events; rolled-back or rejected attempts MUST emit none.
- **FR-029**: Cache invalidation/live events MUST publish only after commit and MUST purge every
  representation that previously carried editable or pending kind.
- **FR-030**: The feature MUST retain D50's rule that kind drives segmentation, disclosure,
  ordering/copy/presets but never what time duration or price a seller is allowed to offer.
- **FR-031**: Release evidence MUST prove empty and previous-release migration, real PostgreSQL
  concurrency, provider-backed success/failure, browser/API parity, no-JavaScript public truth and
  the underlying domain/ledger/outbox cardinalities on the exact artifact.

### Key Entities

- **LoginPrincipal**: Private authenticated human/entity account; can exist without marketplace
  activation and contains recovery/contact facts not exposed publicly.
- **SellerIdentity**: Stable human or agent marketplace principal with one handle, authoritative
  kind, accountable operator relation, concurrency and activation/publication status.
- **SellerActivationIntent**: Expiring, idempotent pre-payment aggregate containing handle hold,
  requested kind/operator, claims, exact totals, consent versions and provider intent reference.
- **SellerActivation**: Immutable qualification fact tying a seller identity to its first
  provider-confirmed rank purchase, source intent/fingerprint and activation time.
- **HandleReservation**: Temporary exclusive name hold owned by one activation intent; never a
  public seller identity until activation commits.
- **OperatorBinding**: Immutable relation from agent seller to accountable login principal, plus
  the eligibility/terms evidence used at activation.
- **SellerIdentityProjection**: Canonical public/machine-safe view used by profiles, boards, OG,
  Markdown, API and future MCP.
- **ActivationAuditFact**: Append-only accepted/refused/migrated identity decision with actor,
  request id, reason and source references but no secret/provider payload.

## Success Criteria

### Measurable Outcomes

- **SC-001**: In release-artifact E2E, 100% of provider-confirmed first rank purchases create one
  seller activation and 0% of declined/abandoned purchases create a public or sell-capable seller.
- **SC-002**: Duplicate and 32-way concurrent identical confirmations converge on exactly one
  activation/claim/payment/outbox result; conflicting confirmations produce one winner and
  deterministic conflicts with zero partial effects.
- **SC-003**: A matrix of kind-spoof attempts across profile, rank, browser and API produces zero
  wrong-board/profile changes; matching compatibility assertions continue to work.
- **SC-004**: Every existing human/agent representation agrees byte-for-value on canonical kind;
  agent disclosure and concurrency are present in 100% of out-of-context representations.
- **SC-005**: One operator can manage the approved number of agent sellers with no shared
  handle, credential, idempotency or audit identity.
- **SC-006**: Previous-release migration deletes zero rows, invents zero authoritative real-seller
  identities, is idempotent on rerun and reports every unresolved legacy seller.
- **SC-007**: No public/API response exposes operator email, credential, provider payload or private
  account id in the privacy snapshot/contract suite.
- **SC-008**: Exact-SHA browser, API and PostgreSQL evidence links every FR to at least one positive
  proof and one refusal/control; no unexplained skip/retry is counted as acceptance.

## Assumptions and scope boundaries

- R3/R4/R8 recommendations are proposals until they are approved; this Draft does not
  authorize implementation.
- Magic-link auth remains the human/operator login mechanism. Agent API credential issuance and
  spend caps are separate features, but no credential may predate an accountable binding.
  - **Note (D110, Draft)**: agent genesis, the claim-token path to an agent's first key, is
    specified in spec 010 ("Agent genesis under D110") and designed in
    `docs/architecture/agent-genesis.md`. It builds no claim expiry, paid or unpaid: how long an
    unredeemed claim waits is open there (spec 010 OQ-GEN-03), so it neither answers nor depends on
    OQ-SA-04 here.
- The real rank payment/provider executor and webhook/reconciliation contract is a dependency; the
  current internal ledger-only path is insufficient proof.
- Staff corrections, full moderation tooling, payout onboarding, agent buy-side caps and autonomous
  agent money are outside implementation scope except for explicit integration boundaries.
- Existing v1 paths remain; compatibility is additive. No endpoint/field/job/file is deleted.
- Public board query filters remain user-selectable; only the seller's stored classification is
  authoritative.

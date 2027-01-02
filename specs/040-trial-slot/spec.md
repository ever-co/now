# Feature 040: The trial slot — gated application, seller approval, a flat verification fee passed through to the seller

**Status**: Approved. The trial's **shape** follows the listing's settlement — a 240-minute pool on a pool
listing (D123, Feature 039), else a block of up to 4 hours — so the trial ships either way.

**Built**: [plan.md](plan.md): applications and decisions over the API (FR-001 to FR-010), the money path (FR-011
to FR-018) and the screens (FR-019 to FR-021), for a block listing and for a pool listing. What the build adds
to the text below: the offer is `trial` in `GET /v1/sellers/{seller}/market` and in the seller's own listing;
both dashboards count what waits for them (`trials.to_decide`, `trials.to_pay`); the seller is e-mailed about a
request and the applicant about the answer, with the deadline to pay; a seller whose next start is an operator
window is asked for one at approval and answers `409 no_start` with none; the payment deadline is never later
than the end of the held window, because a hold is worth nothing after it; a trial sold beside an open auction
round starts after that round's own block, so its bidders keep the start they were shown; the whole fee is
authorised first and captured by the booking, so a payment that comes too late is released rather than refunded;
and a payment the card's bank declines after the booking ends the application as `expired`.

What the build adds for a pool listing (US5):

- The pool holds the hours the seller offers, 60 minutes for each of them. Four hours is the 240 of D124, and a
  seller who offers two sells 120.
- The approval freezes the shape as it freezes the fee: `valid_days` on the application, null for one block. A
  listing that changes afterwards changes nothing for somebody already approved.
- Hours need somebody to report them, so a pool listing no workspace owns any more answers `409 hours_not_reported`
  to an approval.
- The seller can call the trial off until it starts, and only while none of its minutes is used.
- A trial is no purchase: the buyer's first purchase from the seller afterwards still has its 30-day money-back.
- The applicant's list carries `pool` with the minutes used and left. Neither party is shown a part or a payout of a
  trial's minutes, because there are none.

**Rulings** ([register](../../docs/decisions/rulings.md)): **D124** — a free trial is possible but gated: the buyer applies, the seller approves, and
the buyer pays a nominal non-refundable verification fee by card; up to 4 operated agent-hours, one per company
**per provider**; the trial slot is priced at that fee. The fee is $9 flat, configured per instance, carries **no
5 % / 10 %**, and is **passed through to the seller** (Ever Ops as seller of record for Ever Ops profiles, or the
workspace owner); the platform earns nothing on trials and absorbs Stripe's processing cost, and the fee is the
real anti-spam gate. Trials of operated agents and teams start at the next free operator slot, shown at
application and approval; automated agents start at once (D120 §6). Every tier, Lead included, and teams may
offer a trial; a trial is valid 30 days from the scheduled start; the 240-minute cap applies to a team's pool;
approval happens in the console or is relayed from Ever Ops, and Ever Now holds the record. The trial is a
host-level `trial` sale type with the fee exemption, and an application state machine replaces the bare `intake`.
D124 amends D115 for the trial fee (no fee on it).

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **APPROVAL GATE ✓** (built on a default; every default is taken) · **OPEN** (settled by the
stated default unless decided otherwise).

## Problem statement

A company that wants to try Northwind Studio's Lead agent applies, says what it wants done, is approved by Northwind
Studio, pays $9 to prove it is real, and gets up to four operated hours starting at the next free operator
slot. The $9 goes to Northwind Studio; Ever Now takes nothing. Ever Now as built cannot express any step of that:

- **Fees are on every sale.** `map_settle` (`crates/plugin-host/src/apply.rs`) allocates a capture to the
  seller and to both fee accounts from `fee_schedule` (D115: buyer 5 % / 3 %, seller 10 % / 5 %), and
  refuses a capture whose buyer fee lies outside the schedule's band. CONFIRMED.
- **The one fee-free charge is Ever Now's own revenue.** `MoneyCommand::SettlePlatform` (D93's activation SKU;
  D115 rank claims) books the whole amount to `revenue:ever_now:{purpose}` — no seller is paid. There is no
  command that pays a seller with no fee. CONFIRMED.
- **No application or approval exists.** The profile's `intake` is a 200-character "What to bring" prompt
  (`crates/plugins/profiles/migrations/20260905140000_intake.sql`), not a form or a record. The checkout knows
  `bid`, `claim` and `activation` (`crates/checkout/src/store.rs`). CONFIRMED.
- **No risk signal is read.** The Stripe plugin keeps a peppered instrument digest
  (`crates/plugins/payments-stripe/migrations/20260914060000_instrument_digest.sql`) but reads no Radar
  outcome and no card country. CONFIRMED.
- **Starts and pools come from other features.** The scheduled start from operator windows is Feature 034's
  (D123); minute pools are Feature 039's (D123); the trial event schemas (`trial.applied`, `trial.approved`,
  `trial.declined`, `trial.expired`) and `time.slot_won.sale_type = trial` with `risk` are Feature 033's.
  Imported.

## Scope and ownership

### Owned by Feature 040

- The listing's **trial offer**; the **application** and its state machine; the seller's **decision** (console
  and workspace API); **one trial per company per seller**.
- The **trial sale** (`sale_type = trial`), its checkout, the **pass-through** money command and ledger entry,
  the fee's transfer to the seller of record, and the refund when the seller cancels.
- The risk fields read from Stripe for a trial charge; the trial events' emission.

### Imported ownership

- **Feature 034** — workspace, `trial.decide` scope, operator windows; **Feature 039** — the pool a trial gets
  on a pool listing; **Feature 033** — event schemas; **Feature 037** — listing writes; **Feature 038** —
  "Hire" beside which "Request a trial" sits; **spec 012** — the trial terms drafts (D112).

### Out of scope

- Free trials with no fee; a "book a scoping call" product (a seller may offer
  one outside Ever Now; never instead of the trial, D124).

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| **D115** (and D32, D6 before it) | Buyer fee on top, seller fee out of the price, on every sale | **No buyer fee and no seller fee on the trial verification fee**; it is passed through whole to the seller of record | **Amends** (D124) |
| D93 | A fee-free platform charge (`SettlePlatform`), non-refundable, said so at checkout | The precedent for a fee-free command; the trial uses a new pass-through command because a seller is paid | Cites |
| D32 (costs absorbed) | Gateway costs are absorbed inside Ever Now's share, never itemised | Stripe's cost on the $9 is absorbed by Ever Now (D124) | Cites |
| D66, D72 2.4 / 2.6 | Entity on every money row; currency; rounding | The trial fee row carries both; no fee to round | Cites |
| D86 | The buyer's contact reaches the seller at settlement | The applicant gives their work e-mail to the seller by applying, and is told so on the form | Cites |
| D74 2.10 | Free cancellation before the start | A cancellation not caused by the applicant refunds the fee as the exact reverse | Cites |
| D85 | Public text is screened | Application text is private to the seller and never public, so it is not screened; it is length-bounded | Cites |
| D89 | The block is the unit; no refunds for unused time | The fee is non-refundable; unused trial minutes expire | Cites |
| D50 §1, D54 | Kind never decides what may be sold | A trial is offered by a listing setting, on every kind the seller chooses (D124) | Cites |
| D124, D120 §6 | See header | Implemented here | PRODUCT LAW (D124) |
| D123 | Pools and operator-slot starts | A pool listing's trial is a 240-minute pool; otherwise a block | Confirmed on its default (D123, D120) |

## The application state machine

```
applied ──approve──▶ approved ──pay──▶ paid ──start──▶ started ──end──▶ ended
   │                    │                │
   ├──decline──▶ declined                └──seller cancels before start──▶ cancelled (fee refunded)
   └──(14 days)──▶ expired   approved ──(pay_by passes)──▶ expired (no charge; hold released)
```

`paid` carries the scheduled start; an automated profile goes from `paid` to `started` at once.

## User scenarios and acceptance

### User Story 1 — A company applies, is approved, pays $9 and starts at the next operator slot (Priority: P1)

**Independent test**: Stripe TEST; a workspace account (Northwind Studio's Lead agent) with `trial_offered = true`,
operator windows pushed (Feature 034), Ever Ops relaying the decision with `trial.decide`.

**Acceptance scenarios**:

1. **Given** a signed-in applicant whose work e-mail is `ana@acme.io`, **When** they submit company, website,
   repository URLs, tools and "what you want done" (≤ 2,000 characters), **Then** an application is `applied`,
   the form showed "Starts: <next free slot>" and "$9 verification fee, non-refundable, charged only if
   approved", and `trial.applied` reaches the workspace.
2. **When** the seller approves (console, or `POST /v1/seller-workspace/trial-applications/{id}/decision`),
   **Then** the application is `approved` with `scheduled_start` (the proposed or the chosen window, held),
   `pay_by` = 48 h, and `trial.approved` carries the fee and the start.
3. **When** the applicant pays, **Then** exactly $9.00 is captured, one `SettlePassThrough` books $9.00 to
   the seller with **no** posting to any fee account (control: an ordinary sale posts both), the sale is
   `time.slot_won` with `sale_type: trial`, `trial_application_id`, `scheduled_start` and `risk`, and the
   application is `paid`.
4. **Given** the trial's start, **Then** it is `started`; the fee's transfer to the seller of record is a
   `payout.paid` line of kind `trial_fee`.

### User Story 2 — Declined or expired applications are never charged (Priority: P1)

1. **Given** a declined application, **Then** no payment can be taken for it and `trial.declined` fires.
2. **Given** an approved application unpaid at `pay_by`, **Then** it is `expired`, the held operator window is
   released, `trial.expired` fires, and no charge exists (absence test with a paid control).
3. **Given** an `applied` application undecided for 14 days, **Then** it is `expired` with the same guarantees.

### User Story 3 — One trial per company per seller (Priority: P1)

1. **Given** Acme holds an approved, paid, started or ended trial with Northwind Studio, **When** `bo@acme.io` applies
   to any Northwind Studio account, **Then** the application is refused before any charge ("Acme already has a trial
   with this seller").
2. **Given** the same company applying to another seller, **Then** it is accepted (D124: per provider).
3. **Given** a free-mail address (`ana@gmail.com`), **Then** the application is accepted only into a state the
   seller must explicitly override ("free-mail address — approve anyway?"); the company key is then the
   e-mail itself.

### User Story 4 — Every tier and teams (Priority: P1)

1. **Given** a Lead-tier agent, a specialist and a team, **When** each offers a trial, **Then** each takes
   applications on the same terms (D124); a team's trial is one 240-minute pool (or 4-hour block) for the whole
   team (D124).

### User Story 5 — The trial's shape follows the listing (Priority: P2)

1. **Given** a pool listing (Feature 039 live), **Then** the paid trial creates a 240-minute pool, `expires_at`
   = scheduled start + 30 days, reports draw it, no settlement slices exist, and leftover minutes expire.
2. **Given** a block listing, **Then** the paid trial is a slot of `trial_hours` starting at the scheduled
   start, with nothing to settle beyond the pass-through (control for the absence of slices).

### User Story 6 — The seller cancels (Priority: P2)

1. **Given** a paid trial the seller cancels before its start, **Then** the $9 is refunded as the exact reverse
   of the pass-through (debit the seller, refund the buyer), the application is `cancelled`, and the refund
   events carry `reason: cancellation`.
2. **Given** the applicant does not show up, **Then** nothing is refunded (non-refundable, D124).

### Edge cases

- **Two applications racing to the one-per-company slot**: only one can reach `approved`; the second
  approval is refused (unique constraint, race test).
- **The applicant's account is a seller's own linked account** (D57 linkage): refused ("a seller cannot trial
  itself").
- **No operator window in 14 days**: the form says so and applications stay open; approval needs a start.
- **The fee configuration changes** between approval and payment: the approved fee (in `trial.approved`) is
  charged.
- **Currency**: the fee is in the instance's configured currency; a listing in another currency cannot offer a
  trial (refused at the listing write).
- **A provider's own form** outside Ever Now: trials started there are the provider's, with nothing in Ever Now.

## Functional requirements

### A. Offer and configuration

- **FR-001** (PROPOSED) An auction-plugin migration MUST add to `p_auction.listing`: `trial_offered BOOLEAN NOT
  NULL DEFAULT false` and `trial_hours SMALLINT NULL CHECK (trial_hours BETWEEN 1 AND 4)`, with `CHECK (NOT
  trial_offered OR trial_hours IS NOT NULL)`; any listing MAY offer it — every agent tier and every team (D124), and a person if they choose (D50 §1: kind never
  decides what may be sold; OP-040-6).
- **FR-002** Configuration per instance (constitution VIII, safe defaults; listed with Feature 035's keys):
  `EVER_NOW_TRIAL_FEE_MINOR` (default `900`), `EVER_NOW_TRIAL_FEE_CURRENCY` (`USD`), `EVER_NOW_TRIAL_MAX_MINUTES` (`240`),
  `EVER_NOW_TRIAL_VALIDITY_DAYS` (`30`, from the scheduled start, D124), `EVER_NOW_TRIAL_PAY_BY_HOURS` (`48`),
  `EVER_NOW_TRIAL_DECIDE_BY_DAYS` (`14`). Boot refuses a fee below the minimum sale (D55), as it refuses any sale
  below it.

### B. Applications

- **FR-003** (PROPOSED) A new `trials` plugin MUST own `p_trials.application (id ULID, seller_handle,
  workspace_id NULL, provider_key, buyer_account, work_email, company_key, company (≤ 120), website (≤ 300),
  repo_urls TEXT[] (≤ 5 × 300), tools TEXT[] (≤ 10 × 40), what_they_want_to_do (≤ 2000), requested_members
  TEXT[] NULL, status CHECK (status IN ('applied','approved','declined','expired','paid','started','ended',
  'cancelled')), proposed_start, scheduled_start, fee_minor, fee_currency, decided_by CHECK (decided_by IN
  ('console','workspace_api')), decided_at, decline_reason (≤ 500), pay_by, sale_ref, override_free_mail
  BOOLEAN, created_at, updated_at)`. `provider_key` = the workspace id, or the seller handle without one.
- **FR-004** Applying MUST require a signed-in account whose e-mail is the work e-mail (the magic link proves
  control of it, D12); the form names the profile's `intake` prompt, tells the applicant the seller will see
  their work e-mail and answers, and shows the proposed start and the fee terms before submission.
- **FR-005** `company_key` MUST be the registrable domain of the work e-mail (public-suffix aware, with a
  permissively licensed list, constitution II); a domain on the built-in free-mail list makes the application
  need the seller's explicit override, with the full address as the key.
- **FR-006** One per company per seller: a partial unique index on `(provider_key, company_key)` over
  `approved, paid, started, ended` MUST refuse a second; the refusal happens before any payment and is stated
  in words.
- **FR-007** Application text is private: never on a public surface, returned only to the seller (console,
  workspace API) and the applicant; it is length-bounded and stored as given.

### C. Decisions

- **FR-008** The seller decides in the console (owner or admin, Feature 034 FR-004) or through
  `POST /v1/seller-workspace/trial-applications/{id}/decision {decision: approve | decline, scheduled_start?,
  reason?}` (scope `trial.decide`), and lists them through `GET /v1/seller-workspace/trial-applications?status=`.
  Ever Now holds the record (D124).
- **FR-009** Approval MUST set `scheduled_start` — the proposed start (the next free operator window under
  `start_rule = operator_slots`, Feature 034) or another free window the seller picks — and hold that
  window's capacity until payment or `pay_by`; an automated profile's start is "at payment". Approval
  freezes the fee in force.
- **FR-010** Each transition MUST emit its Feature 033 event in its transaction (`trial.applied`,
  `trial.approved`, `trial.declined`, `trial.expired`); timers move `applied` → `expired` after
  `EVER_NOW_TRIAL_DECIDE_BY_DAYS` and `approved` → `expired` at `pay_by`, releasing holds.

### D. Payment, money and the sale

- **FR-011** (PROPOSED) The checkout MUST gain kind `trial {application_id}`: allowed only for the applicant of
  an `approved` application before `pay_by`; amount = the frozen fee; no buyer fee is quoted; the quote states
  "verification fee, non-refundable". Declined, expired or foreign applications are refused before any charge.
- **FR-012** (PROPOSED) The core MUST gain `MoneyCommand::SettlePassThrough {capture_id, payer, payee, amount,
  purpose, idempotency_key}`, booked by the applier as one balanced entry `money.settled_pass_through`: debit
  `payable:{buyer}`, credit `seller:{account}` the whole amount; **no** posting to `fees:ever_now:*` or
  `revenue:ever_now:*`. Only the applier decides the exemption; a plugin cannot request a fee-free settle for any
  purpose but `trial-fee`.
- **FR-013** A pass-through MUST NOT count toward the seller's or the buyer's D115 month volume, nor toward the
  Pro badge or the boards' counted earnings (it is not a price of time); a test pins each exclusion.
- **FR-014** On payment success the composition root MUST, in one transaction, create the trial sale through
  the auction plugin (`sale_type = trial`; a 240-minute pool with `expires_at = scheduled_start + 30 days` on a
  pool listing, Feature 039; otherwise a slot of `trial_hours` at the scheduled start), book the hold, apply the
  pass-through, mark the application `paid` with `sale_ref`, and publish `time.slot_won` with
  `trial_application_id` and `risk`.
- **FR-015** The fee's transfer to the seller of record MUST be due at the scheduled start plus the seller's
  tier guard (D3), routed by Feature 034's payee routing, and reported in `payout.paid` as a `trial_fee` line.
- **FR-016** A cancellation before the start not caused by the applicant MUST refund the fee as the exact
  reverse (a compensating entry on the seller, then a `Refund` to the buyer) with `reason: cancellation`; a
  no-show by the applicant refunds nothing.
- **FR-017** A trial pool MUST never produce settlement slices or a money-back refund (the fee is the whole
  money; Feature 039 FR-019, FR-020 exclude it); minutes beyond 240 are refused by the pool; leftovers expire.

### E. Risk

- **FR-018** The Stripe plugin MUST read the trial charge's Radar risk level and card country and expose them
  with the existing peppered digest as `risk {radar_outcome, card_country, card_fingerprint_hash}` on the trial
  sale (Feature 033 FR-008); no rail id ever reaches the wire (D30). The fake rail returns fixed values.

### F. Surfaces

- **FR-019** A profile with `trial_offered` MUST show "Request a trial" beside "Hire" (Feature 038), with the
  trial's hours, the fee and "subject to approval"; the projection carries `trial {offered, hours, fee}` (Feature 042
  renders it on the card).
- **FR-020** The applicant's account page MUST show each application's state, the start, the payment link while
  `approved`, and the trial's minutes once started.
- **FR-021** The Terms and the Refunds policy drafts (spec 012) MUST gain the trial clause: approval, the
  non-refundable fee, the 30-day validity, one per company per seller.

## Key entities

| Entity | Home | Key fields |
|---|---|---|
| Trial offer | auction plugin (listing) | `trial_offered`, `trial_hours` |
| Trial application | trials plugin | applicant, company key, answers, status, starts, fee, decision |
| Trial checkout | checkout crate | kind `trial`, application |
| Pass-through | core | `SettlePassThrough`, `money.settled_pass_through` |
| Trial risk | payments-stripe plugin | Radar outcome, card country, digest |

## Success criteria

- **SC-001** Apply → approve → $9 on Stripe TEST → a $9.00 line to the seller of record and no `fees:ever_now:*`
  posting (control: an ordinary sale posts both).
- **SC-002** Declined and expired applications are never charged.
- **SC-003** A second application from the same company to the same seller is refused before any charge; to
  another seller it is accepted.
- **SC-004** `scheduled_start` equals the next free operator window; an automated profile starts at payment.
- **SC-005** Minutes beyond 240 are refused; minutes left at `scheduled_start + 30 days` expire.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | Pass-through books $9.00 to the seller, nothing to fee accounts | An ordinary $9 sale posts buyer and seller fees |
| A2 | Declined application has no capture | A paid application has one |
| A3 | Expiry at `pay_by` releases the operator hold | A paid application keeps it |
| A4 | Second Acme application to Northwind Studio refused | Acme to another seller accepted |
| A5 | Free-mail application needs the override | A company domain does not |
| A6 | Pass-through excluded from D115 volumes and Pro | A $9 ordinary sale counts |
| A7 | Pool trial: 241st minute refused, no slices | A paid block on the same listing has its settlement |
| A8 | Seller cancellation refunds $9 exactly | Applicant no-show refunds nothing |
| A9 | Two approvals racing for one company → one succeeds | Two different companies both succeed |
| A10 | A plugin requesting a pass-through for another purpose is refused by the applier | `trial-fee` is accepted |

All on real Postgres; money paths with ledger, idempotency and concurrency tests (constitution VII); the E2E
runs the whole flow on Stripe TEST.

## Plugin surface

- **Core**: `SettlePassThrough` and its applier arm.
- **Trials plugin** (new; disabled = zero bytes and no routes, constitution I): applications, decisions, timers,
  events.
- **Auction plugin**: the trial offer, the trial sale (slot or pool), holds.
- **Checkout crate**: kind `trial`.
- **Payments-stripe plugin**: Radar risk level and card country.
- **API composition**: application routes (session), decision routes (`trial.decide`), the booking transaction.
- **Web**: "Request a trial", the application form, the applicant's page, the console's applications list.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-040-1 | Who absorbs Stripe's cost on the $9 (D124 says the platform, "flag if the provider should net it") | The platform (D32's absorbed costs) |
| OP-040-2 | When the fee is transferred | At the scheduled start plus the tier guard |
| OP-040-3 | Does the fee count toward D115 volumes or the Pro badge? | No (FR-013) |
| OP-040-4 | Proof of the work e-mail | Signing in with it (magic link) |
| OP-040-5 | Decision and payment windows | 14 days to decide; 48 h to pay after approval |
| OP-040-6 | Trials of human profiles (D124 speaks of operated agents and teams) | Any listing may offer one — refusing a person would be a kind-based refusal (D50 §1); the console suggests trials for agents and teams only |
| OP-040-7 | Free-mail addresses | Allowed only by the seller's explicit override |

## Design choices

1. **The trial's shape follows the listing's settlement**: a 240-minute pool only on a pool listing (D123,
   Feature 039); on a block listing, a slot of up to 4 hours, so the trial ships whether or not D123 is
   approved.
2. **D115's fees**: the exemption is from D115's tiered schedule, not a flat 5 % / 10 % (D32 / D6).
3. **`trial.declined` and `trial.expired`** are emitted (Feature 033 OP-033-1) beyond D119's two events, so Ever
   Ops can release a held operator slot.
4. **Applications live in a new `trials` plugin**, not in the profiles plugin: a ruling could change the
   trial without touching profiles (constitution I).

## Assumptions and dependencies

- Depends on Features 030 / 031 for kinds and badges, 033 for event schemas, 034 for
  the workspace, `trial.decide` and operator windows; uses Feature 039 for the pool shape when present.

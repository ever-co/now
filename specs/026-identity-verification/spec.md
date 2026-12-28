# Feature 026: Opt-in identity verification and the ID-verified badge

**Status**: Specification draft — written against **D102**. Nothing in this feature is built. The three
public surfaces that promise the badge (`/pricing`, `/sell`, the dashboard ladder) word it as a promise
until the badge renders.

**D102**: the ID check is opt-in and the seller pays for it (amends D91). D102's
binding constraint is this spec's MUST-CONFIRM: the per-verification price is read from Stripe's own
pricing page before any charge is coded. The fee a seller pays is still an open question.

**Input**: D102; D3, D91, D92, D96 §4 (the payout ladder); D2, D77 (no
Ever Now-held money, Express only); D66, D67, D70, D71, D30 (rail seam, entity, plugin schema); D81 (no real
charge before counsel); D83, D93 (checkout surfaces, the Activation SKU as the fixed-price model);
D82, D97 §1 (staff scopes); D88 (retired handles); spec 017 (dashboard), spec 018 (public profile
snapshot, positive-only verification marks), spec 010 (rail).

## The ruling, and what it amends

The ruling (D102): build Stripe Identity, optional for those who want it, with its cost charged
to the users who opt in.

**Build Stripe Identity. Strictly opt-in. The seller who asks pays the per-verification cost at the
moment they opt in.** Nobody is forced to verify; an unverified seller keeps selling exactly as today.

This **amends D91 (a)**, which funded the check from Ever Now's own money and, *because* it was Ever Now's money,
offered it only after a first settled sale ("an Ever Now-funded check offered to anyone at sign-up is money
burnable by account creation"). The funding changes; the badge, the tier and the guard do not:

| | D3 / D91 / D92 (unchanged) | D91 (a) (superseded) | D102 |
|---|---|---|---|
| What the check is | Stripe Identity document + selfie | — | same |
| What it buys | tier 1: guard 0–24 h from window close; an "ID verified" badge | — | same |
| Who pays | — | Ever Now | **the seller who opts in** |
| When it is offered | — | after the first **settled** sale | **whenever the seller asks** — see GATE-026-003 |
| Is it required | — | offered, not required | **optional, never required** |

> ## 🛑 MUST-CONFIRM before any charge is coded
>
> **Stripe Identity's current per-verification price must be read from Stripe's own pricing page —
> `https://stripe.com/identity/pricing` (or wherever Stripe publishes it on the day) — before the
> charge is set.** This document deliberately states **no price**, and every number this feature
> displays or charges comes from one configuration value (`EVER_NOW_IDENTITY_PRICE_MINOR`) that ships
> **unset**. Do not take a figure from memory, from D3's "~$1.50", from D91, from this spec, or from
> any earlier document: D3's figure is an estimate and not a price. Confirm
> at the same time, from the same source:
>
> 1. the **billing unit** — per verification session, per attempt, or per verified result — because it
>    decides whether a seller's re-submission after `requires_input` costs Ever Now a second fee;
> 2. whether the **matching-selfie option** (D3 says "document/selfie") is priced separately;
> 3. whether Identity is **enabled on every platform entity's Stripe account** (D66: the merchant of
>    record is a variable, so this is per entity, not once), and in **test mode** for the e2e lane;
> 4. whether the price differs by **document country**, which would make one flat seller price a
>    margin decision to be made knowingly.
>
> Until all four are recorded in `research.md` with the date they were read, `EVER_NOW_IDENTITY_PRICE_MINOR`
> stays unset, the feature stays `offered: false`, and the public copy stays in the future tense.

## Evidence labels

- **CONFIRMED**: behaviour exists at the pinned baseline and is supported by source or tests.
- **PRODUCT LAW**: a current ruling or derived product document requires the behaviour.
- **PROPOSED**: this package's implementation shape; it does not become product law.
- **APPROVAL GATE**: implementation remains disabled or fail-closed until it is decided.

These labels are normative. A confirmed shortcut does not override product law, and a proposal does
not close an approval gate.

## Problem statement

Ever Now's payout ladder has three rungs (D3, timed by D92): a new seller waits a 48–72 h guard after the
buyer's refusal window closes; an ID-verified seller waits at most 24 h and carries a badge buyers can
see; a proven seller waits nothing. At the pinned baseline:

- **Tier 1 is unreachable by any seller.** `p_wallet.seller.tier` defaults to 0; the only writer is the
  staff route `POST /v1/staff/accounts/{id}/payout-tier` (`crates/api/src/staff_ops.rs:706`), and
  `GET /v1/my/payouts` hard-codes `"tier": 0` (`crates/api/src/payouts.rs:83`). CONFIRMED.
- **No badge renders anywhere.** The profile card (`apps/web/src/profile/view.ts`) knows the seller's
  kind and verified *links*; the board row (`apps/web/src/routes/tag/[slug].tsx`) knows the kind. Neither
  reads `id_verified_at`, and no public JSON carries it. CONFIRMED.
- **No Stripe Identity call exists.** The Stripe plugin's lifecycle table (`crates/plugins/payments-stripe/src/rail.rs`)
  covers PaymentIntents, Refunds, Transfers, Payouts and Connect; the webhook router
  (`webhook.rs:route`) has no `identity.*` arm. CONFIRMED.
- **The public copy words the badge as a promise** until the badge renders (FR-040).

This feature makes tier 1 reachable by the seller's own choice and their own money, renders the badge on
every public surface that names a seller, and keeps every fact about *who* the seller is at Stripe.

## Scope and ownership

### Owned by Feature 026

- The seller's opt-in from `/dashboard/settings`: eligibility, the price disclosure, consent copy, the
  states a verification passes through, and what the seller sees in each.
- The **Identity Verification SKU**: a fixed-price, seller-paid, non-refundable checkout line item
  through the existing checkout crate, booked like the Activation SKU (D93).
- The rail-neutral identity seam (`begin` a verification, `inspect` it) and its Stripe adapter over
  `VerificationSession`, plus the fake rail's deterministic implementation for tests.
- The webhook arms for `identity.verification_session.*`, their idempotent application, and the pull
  reconciler for a lost delivery.
- The verification record: who, when, which session, what state, what went wrong, and who revoked it.
- The tier consequence (tier 1, the 24 h guard) and the badge on the public profile, the board rows
  and the machine projections; the staff revocation path; the seller-visible failure states.

### Imported ownership

- **Feature 010 / the checkout crate** owns payment truth: the intent, the rail reference, the ledger
  entry, refunds. This feature adds a `Kind`, not a second money path.
- **The wallet plugin** owns the tier and the guard (`guard_hours`). This feature asks it to raise a
  seller to tier 1 and to record `id_verified_at`; it never writes `p_wallet` directly.
- **Feature 018** owns the public profile snapshot; the badge is one additive boolean field in it and
  is rendered by 018's consumers. The badge is a **positive-only** mark under 018 FR-060: no negative
  badge, warning, colour or reordering for the unverified.
- **Feature 017** owns dashboard composition; this feature contributes one settings panel.
- **Feature 011** owns action authority. Until it registers `identity.verification.begin@1` and
  `identity.verification.revoke@1`, the routes here are ordinary session-scoped `/v1/my` routes in the
  existing style (`wallet::my_wallet`, `payouts::onboard`) — the same posture every other `/v1/my`
  write is in today.
- **Feature 012 / D81** owns the legal texts. A real charge for a check is a real charge: nothing here
  takes live money before counsel signs.
- **D96 §4** owns automatic demotion; this feature only states how a revoked verification interacts
  with the ladder.

### Out of scope

- Verifying **buyers** or **Operators** (D93 (b): a cleared payment method is the Operator's check).
- Verifying **agent sellers** — GATE-026-001; the opt-in refuses them with the reason stated.
- Any Ever Now-held copy of a document, a name, a date of birth, an address, a document number, a selfie,
  or Stripe's `verified_outputs`. Ever Now stores **status**, never **identity data**.
- An Ever Now-funded check, a first-sale gate, a subscription, a bundle, a discount or a refund policy beyond
  the one shape in FR-031.
- Payout batching, instant payouts, tier-2 promotion, demotion thresholds (D91 (b)/(c), D96 §4).
- Showing the badge on OG images, the SVG badge or share kits (018 owns those inputs; the field is
  available to them additively, their rendering is a later task).
- A JSON-LD identity assertion. Nothing in schema.org says "a government ID was checked" without
  implying a warranty Ever Now does not give.

## User scenarios and acceptance examples

### User Story 1 — A seller opts in and pays for their own check (Priority: P1)

A signed-in human seller with a claimed handle opens Settings, reads what verification is, what it
costs, what it buys and what it does not, and pays for one check.

**Independent test**: with the feature enabled and a price configured, the settings page shows the
panel with the exact configured price; submitting the opt-in lands on the checkout page for an
"Identity verification" line item at that price with no buyer fee; paying it (fake rail) creates a
verification record in `awaiting_check`.

1. Given the feature is **not** enabled (`EVER_NOW_IDENTITY_VERIFICATION` unset, or set with no price, or
   the rail has no identity capability), when the seller opens Settings, then no identity panel, control
   or copy exists on the page, and `GET /v1/my/identity` answers `offered: false` with the reason
   category — and the test proving that absence flips the flag on as its control.
2. Given the feature is enabled, when the seller opens Settings, then the panel states, in this order:
   that verification is optional; what Stripe will ask for (a government ID and a matching selfie, on
   Stripe's page); the price, rendered from `EVER_NOW_IDENTITY_PRICE_MINOR` with the same formatter the
   checkout page uses; that the charge is non-refundable if the check fails or is abandoned; that a
   verified seller carries an "ID verified" badge and waits a guard of at most 24 h instead of 48–72 h;
   and that the badge says who the seller is, never how good the work is.
3. Given the seller submits the opt-in, when the API prepares the checkout, then a `checkout_intent`
   of kind `identity` exists with `amount_minor = price`, `fee_minor = 0`, `charged_minor = price`,
   lane `capture`, the seller's account, and disclosures naming the charge and its non-refundability;
   and the seller is sent to the existing checkout page (`/pay/{id}`), never to a bespoke one.
4. Given the seller already holds a current verification, or has one in `awaiting_check`,
   `processing` or `requires_input`, when they submit the opt-in again, then the request is refused
   before any checkout is prepared (`409`), with the state named — a second charge for a check that is
   already bought or already passed takes money for nothing (the D93 "already activated" rule).
5. Given the seller is an agent, has no handle, is not activated, or is suspended, when they submit the
   opt-in, then it is refused before any checkout is prepared with the reason stated; an agent's
   refusal says the badge describes a person and whose person is not yet decided (GATE-026-001).
6. Given the seller's card is declined or the checkout is abandoned, when the intent expires, then no
   verification record exists, nothing was charged, and Settings shows the unverified state with the
   opt-in offered again.

### User Story 2 — The check happens at Stripe and the outcome comes back (Priority: P1)

After paying, the seller is taken to Stripe's hosted verification page; Stripe decides; Ever Now learns the
outcome from a webhook (or from its own read-back) and records it exactly once.

**Independent test**: on the fake rail, a paid record produces a `begin` call whose reference is stored;
delivering `identity_verified` for it twice yields one state change, one tier change and one outbox row;
delivering `identity_requires_input` yields the seller-visible reason category and a retry link.

1. Given a checkout of kind `identity` books (payment captured), when the worker acts on the committed
   `identity.verification_paid` event, then it calls the rail's `begin_verification` **outside any
   database transaction**, with an idempotency key derived from the checkout id, and stores the returned
   reference (`vs_…` at Stripe) and the hosted URL against the record; the seller's Settings panel now
   shows "Continue to Stripe" pointing at that URL.
2. Given `begin_verification` fails **retryably**, when the worker retries under the existing rail-call
   bookkeeping, then the record stays `awaiting_check` and the seller sees "starting your check" rather
   than an error; given it fails **permanently** after the configured attempts, then the record becomes
   `failed_to_start`, the seller is told, and the one refund shape in FR-031 is issued.
3. Given Stripe delivers `identity.verification_session.verified` for a known session, when the handler
   applies it, then in one transaction the record becomes `verified` with `verified_at`, the wallet
   plugin records `id_verified_at` and raises the tier to at least 1 (never lowering an existing 2), the
   profile version is bumped, and one outbox event `identity.verified` is written; a redelivery of the
   same event id changes nothing and answers success.
4. Given Stripe delivers `requires_input` with `last_error.code`, when applied, then the record becomes
   `requires_input` carrying **only the code** (never `last_error.reason` free text, which can contain
   document details), Settings shows the seller a plain-words category for that code and the hosted URL
   to try again (Stripe permits re-submission on the same session while it is `requires_input`), and
   nothing about the tier or badge changes.
5. Given Stripe delivers `processing`, then the record becomes `processing` and Settings says so;
   given `canceled`, the record becomes `canceled` and the seller is told the charge is not returned
   (as disclosed at checkout) and that a new check needs a new opt-in; given `redacted`, the record's
   **state is unchanged** (a verified seller stays verified — redaction removes Stripe's copy of the
   data, not the fact that it was checked) and the redaction is recorded.
6. Given a delivery for a session Ever Now does not know, then it is recorded as `ignored:unknown-session`
   and nothing changes; given a delivery for a known session about a **different account** than the
   one that paid (metadata mismatch), then it is refused as a mismatch, audit-visible, and nothing
   changes.
7. Given a `verified` webhook was never delivered, when the sweep runs, then any record older than the
   configured `awaiting`/`processing` age is read back at the rail (`inspect_verification`) and the same
   application path runs on the read-back — the webhook is primary, the read-back is the fallback, and
   neither is the only path.

### User Story 3 — Buyers see who was checked, and nothing else (Priority: P1)

A buyer, crawler or agent reading a verified seller sees a positive mark whose meaning is stated; reading
an unverified seller sees nothing about verification at all.

**Independent test**: a verified seller's profile HTML, board row and `GET /v1/profiles/{handle}` all
carry the mark / `id_verified: true`; an unverified seller's carry no mark, no "unverified" text, no
distinct class or ordering, and `id_verified: false`; the negative-fixture scan finds no session id,
document field, name or date of birth in any representation, log or event.

1. Given a verified seller, when `/@{handle}` renders, then the profile card shows an "ID verified" pill
   beside the kind badge, with an accessible name of exactly "ID verified" and a `title` carrying the one
   ruled sentence: *"Ever Now has checked a government ID and a matching selfie through Stripe Identity. It
   says who this seller is, not how good the work is."*
2. Given a verified seller on any board, when the row renders, then the same pill sits in the seller's
   cell (never a new column — the six-column grid is fixed) and the row height does not change.
3. Given an unverified seller, when any surface renders, then there is no "unverified" text, icon,
   class, muted colour or lower position — the absence is silent (018 FR-060), and the test asserting it
   has a verified control on the same page.
4. Given the public REST/MCP profile, then it carries `id_verified: boolean` and `id_verified_since`
   (`YYYY-MM` or `null`) and **nothing else** about the verification: no session id, no document type,
   no country, no day-precision timestamp, no reason, no attempt count.
5. Given a verified seller's handle is retired (D88) and later reissued to a new holder, when the new
   holder's surfaces render, then they show no badge and no tier — the verification is a fact about the
   **account**, keyed by account id, and no handle-keyed row may carry it forward.
6. Given a verified seller is suspended, then no public surface exists to show the badge on; when
   unsuspended, the badge returns with no new check.

### User Story 4 — A verification is taken away (Priority: P2)

Staff revoke a verification with a reason; a chargeback on the check's own charge revokes it
automatically; the tier and the badge follow at once.

**Independent test**: a staff revocation writes one audit row with the reason, drops the record to
`revoked`, sets the tier to 0, bumps the profile version and writes one outbox event; every public
surface loses the mark at the same profile version; the seller's Settings says it was revoked and offers
a new paid check.

1. Given staff with the D82 scope call `POST /v1/staff/accounts/{id}/identity/revoke` with a reason,
   when applied, then the record is `revoked` with `revoked_at`, `revoked_by`, `reason`; the tier becomes
   0 (the ladder is cumulative — no rung stands on a missing one); the badge disappears everywhere at one
   new profile version; and a call without a reason is refused (`422`), as `set_payout_tier` refuses.
2. Given a chargeback (`charge.dispute.created`) lands on the identity charge, when the dispute inbox
   row is recorded, then the verification is revoked automatically with reason `charge_disputed`
   (PROPOSED — GATE-026-004); if the dispute later closes in Ever Now's favour, the record is **not**
   auto-restored — a human restores it through the staff route with the closed dispute as the reason.
3. Given a revoked seller opts in again, then a new checkout is prepared and a new session begun; the
   old record stays as history, and `id_verified_since` after the new check is the **new** date.
4. Given `recheck_after_days` is configured (GATE-026-002, ships unset), when a verification is older
   than it, then the record becomes `lapsed`, the badge and tier 1 lapse with it, and Settings offers a
   new paid check with the lapse explained; while it is unset, nothing lapses.

### User Story 5 — The seller always knows where the check stands (Priority: P2)

Every state the record can be in has one sentence in Settings that says what is true and what, if
anything, the seller can do.

**Independent test**: a table-driven web unit test renders the panel for every state and asserts the
sentence, the control (or its absence) and the `data-identity-state` attribute.

| state | what Settings says | control |
|---|---|---|
| not offered | *(panel absent)* | — |
| unverified | optional; what Stripe asks for; the price; non-refundable; what it buys; "It says who you are, not how good the work is." | **Verify my ID — {price}** |
| pending_payment | "You started a check but have not paid for it yet." | Resume checkout / Cancel |
| awaiting_check | "Paid. We are starting your check with Stripe." → once the URL exists: "Paid. Continue on Stripe's page to submit your ID." | Continue to Stripe |
| processing | "Stripe is checking your documents. This usually takes minutes; sometimes longer." | — |
| requires_input | plain-words category for the code, e.g. *"The document could not be read. Try again with better light."* | Try again on Stripe |
| verified | "ID verified since {month year}. The badge is on your page; your guard is at most 24 hours." | — |
| canceled | "The check was cancelled before it finished. The charge is not returned, as shown at checkout. A new check needs a new opt-in." | Verify my ID — {price} |
| failed_to_start | "We could not start your check with Stripe, so the charge is being returned in full." | — |
| revoked / lapsed | "Your verification was withdrawn on {date}." / "Your verification lapsed on {date}." | Verify my ID — {price} |

### Edge cases

- **Two tabs opt in at once.** The second preparation returns the first pending checkout (the checkout
  crate's idempotency on the request fingerprint), never a second charge.
- **The seller pays, then Stripe Identity is disabled for the entity.** `begin_verification` fails
  permanently → `failed_to_start` → refund (FR-031). The feature flag must be turned off for that entity;
  a boot-time capability check makes this a configuration error before it is a seller's problem.
- **The webhook arrives before the worker stored the session reference** (the rail answered `begin`,
  Stripe fired `created`/`processing` immediately, the worker had not yet committed). The handler finds
  no record by reference, then looks the record up by `metadata.checkout_id`, which the session carries
  from creation; only if both miss is it `ignored:unknown-session`, and the sweep catches up.
- **A verified seller changes kind to agent** (if the profile editor allows it — 009 OQ-SA-01 is open).
  The badge stays on the account; GATE-026-001 decides whether an agent may *display* it. Until ruled, an
  agent-kind profile hides the mark and the tier stays — fail closed on display, not on the fact.
- **The price changes between the panel render and the checkout.** The checkout quotes from the same
  config value at preparation and the intent stores the amount; a later change does not alter a
  prepared intent, and the panel re-renders the new price on next load. The two numbers a seller can see
  at one moment are always the same number.
- **Stripe's `verified` arrives after a staff revocation** (revoked while `processing`). Revocation wins:
  the state machine has no edge `revoked → verified`; the delivery is recorded `ignored:revoked`.
- **Redelivery storms.** Every identity delivery is guarded by the Stripe plugin's event table
  (`p_payments_stripe.event`) exactly as payment deliveries are; the handler's own transition is
  `WHERE state = …`, so a stale decision updates nothing.

## Functional requirements

### Eligibility and opt-in

- **FR-001** (PRODUCT LAW): Identity verification MUST be **opt-in**. No flow, deadline, payout, listing
  or rank MAY require it, and no seller without it MAY lose anything they have today.
- **FR-002** (PRODUCT LAW): The seller who opts in MUST pay the per-verification price at the moment
  they opt in, as one checkout line item of kind `identity`, through the existing checkout crate; the
  charge MUST carry no buyer fee and no seller fee and MUST be allocated as a platform charge
  (`SettlePlatform`, purpose `identity_verification`) exactly as D93's Activation SKU is.
- **FR-003**: The opt-in MUST be available only to a signed-in account that has a claimed handle, is
  activated, is not suspended, and whose seller kind is `human` (GATE-026-001); every refusal MUST name
  its reason and MUST happen before any checkout is prepared.
- **FR-004**: The opt-in MUST be refused (`409`) while the account holds a record in `pending_payment`,
  `awaiting_check`, `processing`, `requires_input` or `verified` (unless `verified` has lapsed); a
  `canceled`, `failed_to_start`, `revoked` or `lapsed` record MUST NOT block a new opt-in.
- **FR-005**: There MUST be no first-sale gate unless a ruling reinstates one (GATE-026-003); if
  reinstated it MUST be one configuration boolean, not a code change.

### Price and charge

- **FR-006** (APPROVAL GATE — the MUST-CONFIRM callout): The price MUST come from exactly one configuration
  value, `EVER_NOW_IDENTITY_PRICE_MINOR` (integer minor units, launch currency USD per D72), which MUST ship
  **unset**. Code MUST contain no default price and no fallback. While it is unset the feature MUST report
  `offered: false` regardless of the enable flag.
- **FR-007**: The price displayed in Settings, the price on the checkout page, the disclosures text and
  `charged_minor` on the intent MUST be the same value formatted by the same function; a test MUST
  assert byte-equality of the rendered strings.
- **FR-008**: The charge MUST be non-refundable when the check fails, is cancelled, is abandoned, or
  yields a result the seller does not like; this MUST be disclosed in the checkout disclosures
  (`refundability`) and in Settings before the opt-in control.
- **FR-009**: The charge MUST buy **one** verification session. What Stripe bills Ever Now per session,
  attempt or result is the MUST-CONFIRM item; the seller-facing promise is "one check", and any
  difference is Ever Now's cost, never a second charge to the seller.
- **FR-010**: Stripe's cost to Ever Now MUST NOT appear in code, configuration, copy or the ledger's public
  projections; the margin is set by choosing the price, and `research.md` records the
  figure read and the date.

### The verification session

- **FR-011**: A rail-neutral seam MUST exist in the payments contract: `begin_verification(entity,
  account, checkout id, return URL, idempotency key) → { reference, url }` and
  `inspect_verification(entity, reference) → status`. No Stripe type MAY cross it (D67).
- **FR-012**: The Stripe adapter MUST create a `VerificationSession` of type `document` with a matching
  selfie required (D3), `metadata { checkout_id, account_id, entity }`, the seller's return URL on the
  dashboard, and the checkout's idempotency key; it MUST use the hosted `url`, never an embedded modal,
  so the settings page stays runtime-free (constitution IV).
- **FR-013**: `begin_verification` MUST be called by the worker after the booking transaction commits,
  never inside it, under the existing rail-call bookkeeping (`ever_now_rail_call`), with retry on
  `Retryable` and a bounded attempt count on `Permanent`.
- **FR-014**: The fake rail MUST implement the seam deterministically: `begin` returns a reference and a
  local URL; the outcome is chosen by the checkout's metadata (`identity_outcome=verified |
  requires_input:<code> | canceled`) and delivered through the fake's notification vocabulary
  (`identity_verified`, `identity_requires_input`, `identity_processing`, `identity_canceled`,
  `identity_redacted`), so every e2e path is drivable without Stripe.

### Deliveries and state

- **FR-015**: The Stripe webhook router MUST route `identity.verification_session.{created, processing,
  verified, requires_input, canceled, redacted}` on the **platform** audience to
  `NotificationKind::Identity(IdentityEventKind::…)` carrying the session reference, the metadata, and
  for `requires_input` **only** `last_error.code`; any other `identity.*` type MUST be `Unhandled`.
- **FR-016**: The verification record MUST be a state machine with exactly these states and edges:
  `pending_payment → awaiting_check` (booked) · `awaiting_check → processing | requires_input | verified
  | canceled | failed_to_start` · `processing → verified | requires_input | canceled` · `requires_input →
  processing | verified | canceled` · `verified → revoked | lapsed` · `revoked | lapsed | canceled |
  failed_to_start → (new record)`. Every transition MUST be written `WHERE state IN (…)`; an edge not
  listed MUST update nothing and record the attempt.
- **FR-017**: Applying `verified` MUST, in one Postgres transaction: set `verified` + `verified_at`;
  call the wallet plugin to record `id_verified_at` and raise the tier to `max(current, 1)`; bump the
  profile version; write one outbox event `identity.verified {account_id, handle}`. A failure of any
  step MUST roll back all of them.
- **FR-018**: Every delivery MUST be idempotent by the rail's event id (the Stripe plugin's event table)
  **and** by state (FR-016); a redelivery MUST answer success and change nothing, and a test MUST prove
  two deliveries produce one tier change and one outbox row.
- **FR-019**: A delivery whose metadata names an account other than the record's MUST be refused as a
  mismatch, audit-visible, with no change; a delivery for an unknown session MUST be recorded as ignored.
- **FR-020**: The sweep MUST read back (`inspect_verification`) every record in `awaiting_check` or
  `processing` older than a configured age and apply the read-back through the same transition code the
  webhook uses; the age MUST be configuration.

### Tier and badge

- **FR-021** (PRODUCT LAW, D3/D92): A verified seller's guard MUST be tier 1's (`guard_hours(1)`,
  24 h from window close) from the moment FR-017 commits; the wallet's `tier` and `id_verified_at` are
  the only inputs the guard reads, and nothing in this feature computes a guard itself.
- **FR-022**: The badge MUST render on: the profile card (`/@{handle}`), every board row that names the
  seller, `GET /v1/profiles/{handle}` (`id_verified`, `id_verified_since`), the board entries JSON
  (`id_verified`), and the MCP transport of the profile — all from the same fact, keyed by **account
  id**, resolved at the composition root.
- **FR-023** (018 FR-060): The badge MUST be positive-only. An unverified seller's surfaces MUST contain
  no verification-related text, attribute, class, icon or ordering; the boolean `false` in machine JSON
  is the one permitted absence marker.
- **FR-024**: The badge's visible text MUST be "ID verified"; its accessible name MUST be "ID verified";
  its `title` MUST be the one sentence in US3.1, used identically on every surface and in
  `/docs/how-it-works`; it MUST be visually distinct from the verified-**link** ✓ (D58) so the two are
  never read as one claim.
- **FR-025**: The badge's CSS MUST live in the page-scoped stylesheets that own the surfaces
  (`apps/web/src/routes/profile.css`, the board's page CSS) and MUST NOT be added to
  `apps/web/src/app.css`, which is at the 32,768 B inline ceiling; the byte budget check MUST stay green.
- **FR-026**: Rendering the badge MUST NOT change row height, the board's column count, the profile
  card's first-paint layout, or any Lighthouse/TBT measurement beyond noise; the measurement runs
  before and after with the same corpus.
- **FR-027**: The badge MUST follow the profile version: FR-017's bump invalidates every cached
  representation, and the existing live patch for a profile MUST show the mark without a reload.

### Unverify, revoke, lapse

- **FR-028**: Staff holding the D82 account scope MUST be able to revoke a verification with a reason
  through `POST /v1/staff/accounts/{id}/identity/revoke`; a missing reason MUST be refused; the audit
  row MUST carry actor, account, reason, before/after state and the profile version it produced.
- **FR-029**: Revocation MUST set the tier to 0 and clear `id_verified_at` in the wallet plugin (the
  ladder is cumulative), bump the profile version and write one outbox event `identity.revoked`, in one
  transaction; the staff `set_payout_tier` route remains available and unchanged for manual overrides.
- **FR-030** (PROPOSED — GATE-026-004): A dispute opened against the identity charge MUST revoke the
  verification automatically with reason `charge_disputed`; a dispute closing in Ever Now's favour MUST NOT
  auto-restore it.
- **FR-031**: Exactly one refund shape MUST exist: a full refund of the identity charge when Ever Now could
  not start the session (`failed_to_start`), issued through the existing refund command with the
  checkout's idempotency key. No other state MAY refund.
- **FR-032** (APPROVAL GATE — GATE-026-002): `recheck_after_days` MUST be configuration shipping unset;
  when set, a verification older than it MUST become `lapsed` by a scheduled pass with the same
  consequences as FR-029 and reason `lapsed`; while unset, no verification MAY lapse.
- **FR-033**: `redacted` MUST NOT change a `verified` state; Ever Now holds nothing to redact, and the fact
  that a check passed survives Stripe deleting its copy of the data.

### Identity data, privacy, legal

- **FR-034**: Ever Now MUST store, at most: account id, checkout id, rail + session reference, state,
  timestamps, `last_error.code`, revocation actor/reason, redaction time. It MUST NOT store, log, emit
  or forward `verified_outputs`, `last_error.reason`, document type, country, name, date of birth,
  address, id number, selfie or any image; `verified_outputs` MUST NOT be requested on retrieve.
- **FR-035**: No public representation, event, cache key, log line or telemetry MAY carry the session
  reference or the account id of a verified seller beyond what the profile already carries; the
  public-field scan (018 SC-008) MUST include this feature's fixtures and a deliberately-dirty control.
- **FR-036** (D81): No live-mode identity charge MAY be taken before counsel has signed the legal set;
  the Terms MUST gain the identity-check clause (optional; one check per charge; non-refundable; what
  the badge asserts and does not) and the Privacy Policy's §3.4 ("identity documents go to Stripe, not
  to us; we see verification status") MUST be extended to name the optional seller check; test mode
  MUST be gated by the same `EVER_NOW_STRIPE_LIVE_MODE_ACK` posture as every other charge.
- **FR-037**: The seller's consent to Stripe's terms is Stripe's to collect on its page; Ever Now MUST NOT
  claim to have collected it and MUST link to it in the panel.

### Flags, configuration, rollout

- **FR-038**: The feature MUST be behind `EVER_NOW_IDENTITY_VERIFICATION=1`, default off; `offered` MUST be
  true only when the flag is on **and** the price is set **and** the rail reports the identity capability
  for the entity; the reason for `offered: false` MUST be one of `flag_off | price_unset |
  rail_unsupported | entity_not_enabled` and MUST be logged at boot.
- **FR-039**: With the flag off, no route, panel, field, badge or copy of this feature MAY be reachable
  or rendered, and the tests proving that MUST flip the flag as their control.
- **FR-040**: The public copy that words the badge as a promise MUST return to the present tense in the
  same change that turns the flag on for production, and not before.

### Key entities

- **IdentityVerification** — the record: `id`, `account_id`, `checkout_id`, `rail`, `rail_ref`
  (session reference, nullable until `begin` answers), `hosted_url` (nullable, never public), `state`,
  `last_error_code`, `created_at`, `paid_at`, `verified_at`, `revoked_at`, `revoked_by`,
  `revocation_reason`, `redacted_at`, `updated_at`. Keyed by **account**, never by handle. At most one
  row per account in a live state (partial unique index on `state IN (live states)`).
- **IdentityPolicy** — `price_minor` (from `EVER_NOW_IDENTITY_PRICE_MINOR`, no default), `require_selfie`
  (true), `recheck_after_days` (unset), `first_sale_required` (false, GATE-026-003), `awaiting_age`
  for the sweep.
- **Checkout `Kind::Identity`** — one more variant beside `Bid | Claim | Activation`; the `CHECK`
  constraint on `checkout_intent.kind` is widened additively.
- **`NotificationKind::Identity(IdentityEventKind)`** — `Created | Processing | Verified |
  RequiresInput { code } | Canceled | Redacted`.
- **Wallet consequence** — `mark_id_verified(handle, at)` (tier ≥ 1) and `clear_id_verified(handle)`
  (tier → 0) in the wallet plugin's store, beside `set_tier`.

## Success criteria

- **SC-001**: With the flag off, a scan of Settings HTML, `/@{handle}` HTML, a board HTML, the profile
  JSON, the board JSON and the MCP profile finds **zero** identity elements/fields; the same scan with
  the flag on and a verified fixture finds them on every surface — the control passes, the absence
  passes.
- **SC-002**: Price parity: the string rendered in Settings, on `/pay/{id}`, in `disclosures.authorisation`
  and `moneyMinor(charged_minor)` are byte-equal for three distinct configured prices.
- **SC-003**: Idempotency: 2 deliveries of the same `verified` event and 2 concurrent sweeps on the same
  record produce exactly 1 state transition, 1 tier change, 1 profile-version bump and 1 outbox row.
- **SC-004**: State-machine completeness: a property test over every (state, event) pair asserts that
  only the FR-016 edges change state and every other pair records an ignored attempt.
- **SC-005**: Privacy: the negative-fixture scan over every representation, event, log line and audit
  row finds zero occurrences of a session reference, document field, name, DOB or `last_error.reason`,
  and a deliberately-leaking control turns it red.
- **SC-006**: Reissue: a retired-then-reissued handle whose previous holder was verified renders no
  badge, carries `id_verified: false`, and has tier 0.
- **SC-007**: Latency and budget: `/@{handle}` and a board page measure the same Lighthouse score and TBT
  (within the median-of-N noise band) with the badge rendered as without; `check-css-inline.mjs` stays
  under the ceiling; `app.css` byte count is unchanged by this feature.
- **SC-008**: Accessibility: axe on a verified profile and board at desktop and phone widths reports
  zero violations; the badge's accessible name is "ID verified"; contrast ≥ 4.5:1 in both themes.
- **SC-009**: Recovery: with the webhook route disabled, a verified fake session is applied by the sweep
  within one sweep interval of the configured age, and the seller's Settings shows `verified`.
- **SC-010**: Refusals: every refusal in FR-003/FR-004 answers the exact status and sentence in a
  table-driven API test, and no `checkout_intent` row exists after any of them.
- **SC-011**: Real rail: one Stripe **test-mode** verification end to end (`e2e/checkout/identity.spec.ts`)
  — opt-in, pay with a test card, complete Stripe's hosted flow with Stripe's test document, receive
  `verified`, see the badge — passes on the release SHA, and the run's report names the Stripe event ids.
- **SC-012**: Copy: after the flag is on in production, no page reads "coming", "not offered yet" or
  "will carry" about the badge; before it, every page does (the honesty grep has both fixtures).

## Approval gates

- **MUST-CONFIRM — the price (blocks FR-006, every charge, and the flag).** Read Stripe Identity's
  current per-verification price, billing unit, selfie option, per-entity enablement and country
  variance from Stripe's own pricing page; record them in `research.md` with the date; only then set
  `EVER_NOW_IDENTITY_PRICE_MINOR` per environment. **Not ruled; not readable from any document in this repo.**
- **GATE-026-001 — Agent sellers.** Whether an agent seller may verify (and whose ID — the Operator's?)
  and display the badge. Until ruled: the opt-in refuses `kind = agent`, an agent-kind profile shows no
  mark. **Not ruled.**
- **GATE-026-002 — Expiry / re-check cadence.** Whether a verification lapses and after how long.
  Until ruled: `recheck_after_days` unset, nothing lapses (FR-032). **Not ruled.**
- **GATE-026-003 — The first-settled-sale gate.** D91 (a) gated the offer behind a first settled sale
  *because* Ever Now paid; this spec reads the gate as moot once the seller pays (the way D92 read D50's
  short-block exclusion as moot once transfer-at-win was withdrawn), and ships it as `first_sale_required
  = false` with the boolean present. **Reading recorded, not ruled; it may be reinstated by configuration.**
- **GATE-026-004 — Revocation on chargeback, and the tier consequence.** FR-030 (auto-revoke on a
  dispute against the identity charge, no auto-restore) and FR-029 (revocation → tier 0, the ladder being
  cumulative) are PROPOSED consistency rules, not rulings. **Not ruled.**
- **COUNSEL-026-001 (D81)** — the Terms' identity-check clause and the Privacy Policy extension; no live
  charge before the legal set is signed. **With counsel.**

## Assumptions and dependencies

- The checkout crate's Activation SKU path (`quote_activation`, `Kind::Activation` in `prepare`,
  `booking`, `disclosures`, `sessions`) is the model; this feature adds a parallel `Kind::Identity` and
  a parallel plugin (`crates/plugins/identity`, D21 — everything is a plugin) that publishes
  `identity.verification_paid`, and does **not** touch the bid or claim lanes.
- `p_wallet.seller` is keyed by **handle** (`crates/plugins/wallet/migrations/20260831040000_wallet_schema.sql`).
  This feature keys its own record by account id and resolves handle → account at the composition root.
  **Finding to verify in phase 1** (pre-existing, outside this feature's write set): a retired and
  reissued handle would inherit the previous holder's `p_wallet.seller` row, tier included, unless
  retirement clears it; SC-006 makes that visible, and the fix belongs to the wallet plugin.
- The Stripe plugin's platform-audience webhook (`/v1/webhooks/stripe`, `/v1/webhooks/stripe/entity/{entity}`)
  is where `identity.*` events arrive; Identity events are platform events, not Connect events.
- `async-stripe 1.0.0-rc.8` (D67) exposes `VerificationSession` create/retrieve in `stripe_misc`;
  if the pinned crate lacks it, the adapter uses the crate's raw request client rather than bumping the
  pin (D67 is exact).
- Feature 011 has no registry entry for identity actions; the routes here are session-scoped `/v1/my`
  routes in the current style and will be re-homed under 011 when it lands, as every other `/v1/my` write
  will be.
- Stripe Identity **test mode** provides a simulated verification path; SC-011 assumes it can be driven
  by Playwright the way the hosted Checkout page is driven in `e2e/checkout/`. If it cannot, SC-011 is
  satisfied by a documented manual run with the Stripe event ids recorded, and the e2e lane is marked
  skipped-by-name, never silently green.
- D96 §4's seller-side refusal-rate demotion is unbuilt and threshold-unset; its interaction with this
  feature is limited to FR-029's consequence and needs no change here.

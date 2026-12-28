# Feature 037: Fixed-price listings, hour blocks with seller-set discounts, parallel sales, team billing modes

**Status**: Approved. The fixed-price mode has an hourly list price, hour blocks with seller-set discounts and
**no D9 ratchet** (OP-037-1; amends D9). `per_member` billing and pool settlement come with Feature 039 (D123).

**Rulings** ([register](../../docs/decisions/rulings.md)): **D122** — the provider decides block discounts, per profile, in Ever Now (0 % is
the default); a team's bundle rate has no floor, so the provider sets any team price; there are two team billing
modes, "Billed per member" and "Billed as a team", with a one-sentence explanation on every surface. Prices are part of the workspace API (D120). Ever Now had no
list price, price list or block discount, so this feature adds a fixed-price listing mode with an hourly list
price, optional prepaid hour blocks with seller-set discounts, and no D9 ratchet. Parallel sales up to
`concurrency` belong here; Feature 034 keeps the serial queue.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **APPROVAL GATE ✓** (built on a default; every default is taken) · **OPEN** (settled by the
stated default unless decided otherwise).

## Problem statement

A provider such as Northwind Studio sells at list prices: a rate per operated agent-hour, a rate per team, and
blocks of 10, 20 or 40 hours with a discount the provider chooses. Ever Now as built has no list price:

- **A price is a floor that only rises.** `p_auction.listing (seller PK, block_nanos, floor_minor, currency,
  pending_floor_minor, paused, lead_offset_nanos ≤ block_nanos, queue_until, escrow)`
  (`crates/plugins/auction/migrations/20260830160000_auction_schema.sql`, `20260830180000_escrow.sql`).
  `store::record_sale` "records a sold slot and advances the seller's queue tail and ratchet": the floor
  becomes the winning bid (D9); a seller lowers it only by an explicit reset (`PUT
  /v1/sellers/{seller}/floor`, `pending_floor_minor`). CONFIRMED.
- **Buy-now sells one block at or above the floor.** `engine::decide_buy_now` refuses a bid under the floor,
  captures `bid + buyer fee` at once, settles at sale (or at escrow release, D40) and schedules the transfer
  at `slot.end + release_window` (2 h under an 8-hour block, else 24 h) plus the seller's tier guard (D92,
  D3). The buy panel's control reads **"Take it now"** (`apps/web/src/market/view.ts`, the product
  lexicon). CONFIRMED.
- **One sale at a time per seller.** Every sale starts at `slot_commitment = max(close, queue_until) +
  lead` and pushes `queue_until` by one block; the auction plugin knows nothing of `concurrency`, which
  lives on `p_profiles.profile` (default 1, humans capped at 1). CONFIRMED.
- **No list price, price list, block discount or multi-block purchase** anywhere in `crates/`. The checkout
  knows three kinds — `bid`, `claim`, `activation` (`crates/checkout/src/store.rs` `Kind`). CONFIRMED.
- **Fees are D115's tiers**, configuration rows in `fee_schedule` (buyer 5 % / 3 % above $1,000 a month,
  seller 10 % / 5 %, marginal, calendar month UTC); the buyer fee is quoted and frozen at checkout, the seller
  fee fixed at each settlement (`crates/plugin-host/src/apply.rs` `map_settle`); `Settle` refuses a buyer
  fee outside the schedule. CONFIRMED.
- **D89 withdrew `pricing_mode`**: "There is no `pricing_mode`. Every sale is a block sale"; unused time is
  never refunded. `tools/check-feature024-d89.mjs` fails CI on `pricing_mode` and on metered-settlement
  vocabulary in source, schemas, OpenAPI, MCP, SDK and runtime. CONFIRMED.

## Scope and ownership

### Owned by Feature 037

- The listing's **mode** (`auction` | `fixed_price`), the **hourly list price**, **hour-block offers** with
  seller-set discounts, and the fixed-price **purchase lane** (checkout, direct API, engine, receipt).
- **Parallel sales** up to the profile's concurrency for fixed-price listings.
- **Team billing modes** (`per_member` | `team_rate`), member rates, their badge texts and sentences.
- The console and workspace-API fields for all of the above.

### Imported ownership

- **Feature 039 (D123)** owns `settlement = pool` — what a purchase becomes when its minutes are
  drawn down by usage reports and settled per report. This feature sells; Feature 039 decides when the
  seller is paid for a pool sale. **"Billed per member" exists only on pool settlement** (FR-024).
- **Feature 034** owns the workspace API route and operator windows (`start_rule`); **Feature 033
  (Feature 033)** owns `listing.updated` and the `time.slot_won` fields this feature fills (`list_price_minor`,
  `discount_bps`, `block_hours`, `billing_mode`); **Feature 030** owns `team_member`; **Feature 042** owns
  the card fields; **spec 029** owns the fee schedule.

### Out of scope

- Per-minute settlement, pools, money-back refunds (Feature 039); trials (Feature 040).
- Block offers on auction listings; subscriptions; price lists in more than one currency per listing.

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| **D9** | The floor only rises: each sale sets it to the winning price; only the seller resets it | **No ratchet on a fixed-price listing**: a sale never moves the list price; "last sold at" stays as history (rule 2) | **Amends ✓ D122** — filed as D122 |
| D44 | Slot size and pricing choices are explained, never a bare dropdown | Mode, list price, offers, discounts and billing mode are each an explained choice | Cites |
| D50, D55 | Minimum sale $5, on the sale, never on the rate | Every offer's price must reach $5; an offer that cannot is shown greyed with its reason | Cites |
| D53, D89 | Humans from 15 minutes; no `pricing_mode`; the block is the unit; no refunds for unused time | A fixed-price purchase is a block sale (one capture, one block); **no `pricing_mode` is introduced**; pools are Feature 039's | Cites |
| D115, D72 2.4 / 2.6 | Tiered fees, frozen buyer quote, seller fee at settlement; currency everywhere; fees round up | Fees on the discounted price, exactly as on any sale | Cites |
| D01, D40, D92, D3 | Buy-now captures at once; escrow releases on the buyer's answer; transfer after the refusal window and the tier guard | Unchanged for fixed-price block sales | Cites |
| D36 | Lead time ≤ one block, a concrete start before payment | Each purchase shows its start before payment | Cites |
| D74 §2.11 | One open round per seller | Kept for auction listings; fixed-price listings open no rounds | Cites |
| D10 | Wash-trade defences | No ratchet removes the incentive to fake a high "last sold at" on a fixed-price listing | Cites |
| D54, D50 §1 | Kind never decides what may be sold | Nothing here reads `kind`; billing-mode validation reads member rates, not kind | Cites |
| D122, D120 | See header | Implemented here | PRODUCT LAW (D122) |
| D123 | Minute pools, per-report settlement | `per_member` billing and pool settlement are available only once Feature 039 is built | Confirmed on its default (D123) |

## Concepts

- **List price** — the seller's price per hour on a fixed-price listing, in the listing's currency.
- **Offer** — what a buyer can take on a fixed-price listing: **one block** (the listing's block length, at
  list price) and up to five **hour blocks** (e.g. 10 / 20 / 40 hours) with a discount each.
- **Purchase** — one capture, one sale, of one offer, at the price quoted when the checkout was created.
- **Lane** — one of `concurrency` parallel queues of a fixed-price listing.

## User scenarios and acceptance

### User Story 1 — A provider lists an operated agent at $29 an hour (Priority: P1, PRODUCT LAW D122)

**Acceptance scenarios**:

1. **Given** a seller in the console (or Ever Ops through Feature 034's listing route), **When** it sets mode
   **Fixed price**, list price $29.00/h, block 1 hour, offers 10 / 20 / 40 hours at 0 %, **Then** the profile
   shows "$29/h", the three offers with their totals ($290, $580, $1,160), and one `listing.updated` fires.
2. **Given** an offer whose price is under $5 (a $19/h list price with a 15-minute block = $4.75), **Then**
   the write is refused with D55's sentence and the option is shown greyed with its reason.
3. **Given** an open auction round on the listing, **When** the seller switches to fixed price, **Then** the
   switch is refused with the round's lock sentence (spec 017 FR-027); after the round settles it succeeds.

### User Story 2 — A buyer takes a 10-hour block (Priority: P1)

**Independent test**: Stripe TEST, a buyer with no purchases this month.

**Acceptance scenarios**:

1. **Given** the listing above, **When** the buyer opens checkout for the 10-hour offer, **Then** the quote
   shows list price $29.00, 10 hours, discount 0 %, price $290.00, buyer fee $14.50, total $304.50 and
   "Starts: <date>" before payment; the capture is exactly $304.50.
2. **Given** a 10 % discount on that offer, **Then** price $261.00, buyer fee $13.05, total $274.05.
3. **Given** the sale settles in the seller's first $1,000 of the month, **Then** the seller fee is $29.00
   (10 %), rounded up per D72 2.6, and the books balance (D115).
4. **Given** the sale, **Then** the list price is unchanged; **Given** an auction listing's buy-now at $35
   over a $29 floor (control), its floor becomes $35 (D9).
5. **Given** the seller changes the discount after the buyer's checkout was created, **Then** the buyer is
   charged the quoted price; the next checkout gets the new one.

### User Story 3 — Parallel sales up to concurrency (Priority: P1)

**Acceptance scenarios**:

1. **Given** a fixed-price agent with concurrency 3 and three buyers checking out at once, **Then** all three
   start at the earliest start (three lanes), and a fourth buyer is shown the end of the earliest lane as
   its start.
2. **Given** concurrency 1, **Then** sales queue exactly as today (control).
3. **Given** two buyers racing for the last free lane, **Then** they get different starts and no lane holds
   two overlapping sales (race test on real Postgres, 100 iterations).

### User Story 4 — A team billed as a team (Priority: P1)

**Acceptance scenarios**:

1. **Given** JS Ninjas, `billing_mode = team_rate`, list price $85/h, **Then** the team page, the board row,
   the checkout and the receipt show the badge **"Billed as a team"** and its sentence, and a 20-hour block
   charges 20 × $85 less its discount plus the buyer fee.
2. **Given** the same team with `billing_mode = per_member` while Feature 039 is not live, **Then** the write
   is refused: "Billed per member charges each member's own minutes, which needs usage reports — not
   available yet".

### User Story 5 — A team billed per member (Priority: P2, PRODUCT LAW D123 via Feature 039)

1. **Given** Feature 039 live and a team with three members at $29, $39 and $19, **When** the seller chooses
   **Billed per member**, **Then** the listed rate is $87/h (their sum), each member shows its rate, the
   badge reads "Billed per member" with its sentence, and the listing's settlement is `pool`.

### User Story 6 — An auction profile still works (Priority: P1)

1. **Given** a listing left on `auction`, **Then** bidding, buy-now, the ratchet, the round freeze and the
   board are byte-for-byte today's behaviour (the existing E2E suite passes unchanged).

### Edge cases

- **Switching fixed → auction**: the next round opens at the stored `floor_minor`, which the console asks for
  in the same write (no silent carry-over of the list price as a floor).
- **A paused fixed-price listing** (D43): no checkout, the offers render greyed with "not selling right now".
- **Concurrency lowered below running lanes**: running and scheduled sales keep their lanes; new sales use
  the lowered count.
- **Operator windows** (Feature 034, `start_rule = operator_slots`): a purchase needs a free lane **and**
  window capacity at its start; the start shown is the first instant both hold.
- **Escrow listings** (D40): a fixed-price purchase is held to release exactly like a buy-now today.
- **Currency**: offers are priced in the listing's currency only; a buyer never sees a conversion (D72).
- **An Operator's agent buying** (D4): the direct lane counts the total against the key's per-bid and per-day
  caps (D96 §2) exactly as a buy-now bid does.

## Functional requirements

### A. Mode and list price

- **FR-001** (PROPOSED) An auction-plugin migration MUST add to `p_auction.listing`: `mode TEXT NOT NULL
  DEFAULT 'auction' CHECK (mode IN ('auction','fixed_price'))`, `list_price_minor BIGINT NULL CHECK
  (list_price_minor > 0)`, with `CHECK (mode = 'auction' OR list_price_minor IS NOT NULL)`. Existing rows
  stay `auction`, byte for byte.
- **FR-002** The list price is **per hour** in the listing's currency, at most 4 decimal places of the major
  unit once expressed per hour (constitution III); it is stored in minor units and every derived price is
  computed in exact decimal (`rust_decimal`, D72), never in floating point.
- **FR-003** A mode switch MUST be refused while a round is open (the spec 017 FR-027 sentence) and applies
  to the next sale; a switch to `auction` MUST carry the floor the next round opens at (D55 minimum).
- **FR-004** (PRODUCT LAW D122) A sale on a `fixed_price` listing MUST NOT write `floor_minor`,
  `pending_floor_minor` or `list_price_minor`: `store::record_sale` takes the listing's mode and skips the
  ratchet for `fixed_price`. "Last sold at" stays the price of the last sale, as history (D9 rule 2).
- **FR-005** A fixed-price listing opens **no auction round**; `close_due` and the round-opening job skip it.

### B. Offers

- **FR-006** (PROPOSED) An auction-plugin migration MUST add `p_auction.block_offer (seller TEXT NOT NULL
  REFERENCES p_auction.listing(seller), hours INT NOT NULL CHECK (hours BETWEEN 1 AND 1000), discount_bps
  INT NOT NULL DEFAULT 0 CHECK (discount_bps BETWEEN 0 AND 9000), position SMALLINT NOT NULL, PRIMARY KEY
  (seller, hours))`, written wholesale (the submitted list replaces the stored one in one transaction), at
  most five rows per listing.
- **FR-007** Every fixed-price listing MUST also offer **one block** of its own block length at list price
  (no discount); the block ladder of D44 / D53 still governs the block length.
- **FR-008** An offer's price MUST be `floor_to_minor(hours × list_price × (1 − discount_bps / 10 000))`
  (rounded **down** to the minor unit, so a discount never costs the buyer more than its stated percentage),
  and MUST be at least the minimum sale (D55) — a write that would create an offer under it is refused with
  D55's sentence; the one-block offer follows the same rule.
- **FR-009** Fees MUST be computed on the offer's price exactly as on any sale: the buyer fee quoted and
  frozen at checkout from the buyer's month (D115), the seller fee at settlement, both rounded up (D72 2.6),
  read from `fee_schedule`. The discount is the seller's; Ever Now's fees are never discounted by it.
- **FR-010** Offer edits and list-price edits MUST apply only to checkouts created after the commit; a
  checkout intent carries its quote (list price, hours, discount, price, buyer fee, total) and is charged
  exactly that (D32 consequence 3 / D115: "the charge is exactly what was quoted").

### C. The purchase lane

- **FR-011** (PROPOSED) The checkout MUST gain kind `purchase` (`crates/checkout/src/store.rs` `Kind`):
  `POST /v1/checkout/intents {kind: "purchase", seller, offer: "block" | "hours:<n>", locale, email?,
  idempotency_key, accept}`; `amount_minor` is not accepted for it (the price is the seller's, not the
  buyer's). Its quote MUST carry `{list_price_minor, hours | block_minutes, discount_bps, price_minor,
  buyer_fee_minor, total_minor, currency, starts_at}`.
- **FR-012** A signed-in buyer or an Operator's key MUST be able to purchase directly with
  `POST /v1/sellers/{seller}/purchases {offer, idempotency_key}` (the direct lane, saved instrument), under
  the key's caps (D96 §2) and the same refusals as a buy-now bid.
- **FR-013** A purchase MUST be one capture of the quoted total and one sale: a `p_auction.slot` whose length
  is the offer's hours (or the block), `sale_type = buy_now`, starting at the lane start (FR-016), with
  `time.slot_won` carrying `list_price_minor`, `discount_bps`, `block_hours` and `billing_mode` (Feature
  033 FR-005).
- **FR-014** With `settlement = block` (the only settlement until Feature 039 ships, and its default after),
  a purchase MUST settle and transfer exactly as a buy-now does today: settle at sale (or at escrow release,
  D40), transfer at `slot.end + release_window` plus the seller's tier guard (D92, D3). D89's checkout line
  — *no refunds for unused time; the block is what you bought* — MUST appear on the quote.
- **FR-015** Idempotency and concurrency: the same `idempotency_key` with the same body MUST return the same
  sale; with a different body, `409 idempotency_mismatch`; two concurrent purchases MUST never be given
  overlapping time on one lane.

### D. Parallel sales

- **FR-016** (PROPOSED) A fixed-price listing MUST sell on `concurrency` lanes: `p_auction.listing_lane
  (seller, lane SMALLINT CHECK (lane >= 0), queue_until TIMESTAMPTZ NOT NULL, PRIMARY KEY (seller, lane))`,
  lane 0 being the listing's existing `queue_until`. A purchase takes the lane with the earliest
  `queue_until` under a row lock; its start is `max(now, lane.queue_until) + lead` (D36), and, under
  `start_rule = operator_slots`, the first instant at or after that with free window capacity (Feature 034
  FR-039); the lane's `queue_until` advances to the sale's end.
- **FR-017** The profile's `concurrency` MUST be read by the API composition and handed to the auction
  engine as an input (the pattern `transfer_due` uses for the tier guard); the auction plugin reads no
  profile table. Auction listings keep one queue and one open round (D74 §2.11).

### E. Team billing modes

- **FR-018** (PROPOSED) `p_auction.listing` MUST gain `billing_mode TEXT NULL CHECK (billing_mode IN
  ('per_member','team_rate'))`. `team_rate`: the list price is the team rate. `per_member`: the list price is
  the sum of the members' rates (FR-020) and is recomputed in the same transaction as any member-rate write.
- **FR-019** (PROPOSED) A profiles-plugin migration MUST add `rate_minor BIGINT NULL CHECK (rate_minor >
  0)` and `currency TEXT NULL` to `p_profiles.team_member` (moved here from Feature 030, OP-030-3), with
  `CHECK ((rate_minor IS NULL) = (currency IS NULL))`.
- **FR-020** `billing_mode = per_member` MUST be refused unless every published member has a rate in the
  listing's currency (a refusal about missing rates, not about kind — D50 §1) **and** the listing's
  settlement is `pool` (Feature 039). Until Feature 039 ships, `per_member` is refused with the sentence in
  US4.2.
- **FR-021** The badge and its sentence MUST render on the team page header under the rate, on board rows,
  at checkout, on the receipt and in the projection (`billingMode`), identically (D62, D73):
  - **Billed as a team** — with block settlement: *"One team rate per hour of the team's time you book."*;
    with pool settlement (Feature 039): *"One team rate per hour; an hour counts whenever at least one
    member is working."* (D122).
  - **Billed per member** (pool settlement only): *"Each member's own hourly rate, only for the minutes
    that member works; idle members cost nothing."* (D122).
- **FR-022** No price floor beyond the minimum sale applies to a team (D122); D55 still binds every offer.

### F. Console, API, events, projection

- **FR-023** The console listing editor MUST offer mode, list price, offers and discounts, and (for a
  declared team) billing mode and member rates, each with a one-sentence explanation (D44); Feature 034's
  `PUT /v1/seller-workspace/accounts/{id}/listing` and `PUT /v1/sellers/{seller}/listing` MUST accept the
  same fields (`mode`, `list_price_minor`, `offers[] {hours, discount_bps}`, `billing_mode`) through the
  same store function, refusing unknown fields as today.
- **FR-024** Every committed listing change MUST emit one `listing.updated` (Feature 033 FR-015) carrying
  the full listing as held, including mode, list price, offers with their prices, billing mode.
- **FR-025** `GET /v1/sellers/{seller}/market`, the profile's market panel and the board rows' live price
  (D113) MUST show the list price for a fixed-price listing ("$29/h"), the offers with totals, the next
  start per FR-016, and "Take it now" on the purchase control (the lexicon); MCP `get_current_auction` MUST
  return `mode` and the offers for a fixed-price listing.
- **FR-026** The receipt MUST itemise list price, hours, discount, price, buyer fee and total (D115
  consequence 1: every surface states the same schedule).
- **FR-027** A block that will not be given MUST hand its time back to the seller's
  queue when it is the TAIL of its lane. That covers a block voided because its capture was declined
  (Feature 033 FR-011: "not sold time") and a block the buyer cancelled before its start. The lane's
  tail (`listing.queue_until` / `listing_lane.queue_until`) moves back to the end of the latest block
  still standing on that lane, or to no later than now when none stands. A block in the middle of a
  lane keeps its place: the queue only appends, and moving the blocks after it would move times
  already promised to their buyers.

## Key entities

| Entity | Home | Key fields |
|---|---|---|
| Listing (extended) | auction plugin | `mode`, `list_price_minor`, `billing_mode` |
| Block offer | auction plugin | seller, hours, discount, position |
| Listing lane | auction plugin | seller, lane, queue tail |
| Team member rate | profiles plugin | `team_member.rate_minor`, `currency` |
| Purchase checkout | checkout crate | kind `purchase`, offer, frozen quote |

## Success criteria

- **SC-001** A fixed-price 10-hour block sells at its quoted total on Stripe TEST with fees booked per D115,
  and the list price is unchanged after the sale while an auction control's floor rises.
- **SC-002** A discount change applies to the next checkout only.
- **SC-003** Three concurrent purchases on concurrency 3 start in parallel; no lane ever overlaps (race test).
- **SC-004** A `team_rate` team's purchase charges correctly; `per_member` is refused until Feature 039 and,
  once live, lists the sum of member rates.
- **SC-005** Every auction-listing test passes unchanged.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | $29/h × 10 h, 0 % → capture $304.50; seller fee $29.00 | A 10 % offer captures $274.05 |
| A2 | Fixed-price sale leaves `list_price_minor` and `floor_minor` untouched | An auction buy-now at $35 raises its floor to $35 |
| A3 | Discount edited after checkout creation → quoted price charged | A checkout created after the edit gets the new price |
| A4 | Offer under $5 refused with D55's sentence | The same offer at $5.00 is accepted |
| A5 | Mode switch during an open round → refused | After the round settles → accepted |
| A6 | Concurrency 3: three racers share one start on three lanes | Concurrency 1: they queue serially |
| A7 | `per_member` refused without pool settlement | `team_rate` accepted on the same team |
| A8 | `listing.updated` once per committed write, none for a no-op re-save | A one-field change emits one |
| A9 | Receipt itemises list price, discount, buyer fee, total | A receipt fixture missing the discount line fails |
| A10 | Idempotent replay returns the same sale | A different body under the same key → `409` |

All on real Postgres; money paths with ledger, idempotency and concurrency tests (constitution VII).

## Plugin surface

- **Auction plugin**: `mode`, list price, offers, lanes, the purchase decision (`decide_purchase`, beside
  `decide_buy_now`), the ratchet skip, `listing.updated` payload.
- **Profiles plugin**: member rates.
- **Checkout crate**: kind `purchase`, the frozen quote, the receipt lines.
- **API composition**: the purchase routes, concurrency hand-in, listing bodies, market read, MCP read.
- **Web**: the listing editor, the offers on the profile and the buy panel, billing-mode badges.
- No new money command: a purchase is `Capture` + `Settle` (+ `Transfer`) as a buy-now is.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-037-1 | **D122** — the fixed-price mode exists, with no D9 ratchet | **Taken (D122):** As specified (FR-001–FR-005) |
| OP-037-2 | Rounding of a discounted offer | Down to the minor unit (FR-008) |
| OP-037-3 | Offers per listing; maximum discount | Five hour blocks plus the one-block offer; discount ≤ 90 % |
| OP-037-4 | Hour blocks on auction listings | Not offered (fixed-price only) |
| OP-037-5 | Checkout kind name | `purchase` |
| OP-037-6 | `team_rate` sentence under block settlement | "One team rate per hour of the team's time you book" — the D122 sentence ("an hour counts whenever at least one member is working") describes metering and is shown only with pool settlement |
| OP-037-7 | Parallel sales on auction listings | No (one open round per seller, D74 §2.11) |

## Design choices

1. **No `pricing_mode`.** Fixed-price listings of Ever Ops-operated profiles are not `per_minute`: D89 rules out
   `pricing_mode` ("Every sale is a block sale") and CI's D89 absence gate refuses the name. Pool
   settlement is Feature 039's `settlement = pool`, behind D123, never derived from `managed_by` or kind.
2. **"A block purchase creates a minute pool" is conditional.** Under D89 (today's law) a purchase is a block
   sale settled as buy-now is; it becomes a pool only on a `pool` listing once Feature 039 is built.
3. **"Billed per member" requires pool settlement.** D122's own definition — idle members cost nothing — is
   metered by construction; on block settlement it cannot be true, so the mode is refused there (FR-020).
4. **The "Billed as a team" sentence depends on settlement** (FR-021, OP-037-6) so that no surface promises
   metering a block sale does not do.
5. **Rounding stated**: an offer's price rounds down to the cent (FR-008), and fees follow D115's tiers rather
   than a flat 5 % on top (the buyer's tier may be 3 %).
6. **Parallel lanes** (FR-016) belong to this feature; Feature 034 hands them over.

## Assumptions and dependencies

- Depends on Feature 030 for `team_member` and on Feature 034 for the workspace listing route
  and operator windows; fills fields Feature 033 defines. Pool settlement and `per_member` wait for
  Feature 039.
- A provider's prices are seller data entered through this feature, not constants in it.

# Feature 039: Usage reports, minute pools and settlement per report

**Status**: Approved. Minute pools and settlement per report apply to pool listings (OP-039-1), and unused
minutes **settle to the seller** at expiry (OP-039-3), amending D89 and the D3 / D72 §2.5 / D92 clock; D120 names
hosted Ever Ops's payee. The D89 CI gate (`tools/check-feature024-d89.mjs`) gains its counted exemption in the
change that builds this feature (FR-028), never before.

**Built**: all three phases of [plan.md](plan.md): pool listings, the pool of a sale, usage reports, their slices
and payouts, corrections, expiry, the hours on the boards and `usage.accepted` (FR-001 to FR-019, FR-024a, FR-026), then
the 30-day money-back, cancellation, staff resolution of a pool's dispute and the read-backs (FR-020 to FR-024), then the
buyer's page `/dashboard/hours`, the setting in the workspace console, the checkout's sentences and the policy texts
(FR-025, FR-027, FR-029). What the build adds to the text below:

- A pool is sold on a **fixed-price** listing only. An auction's winner is charged by a hold on one block of time, and a
  listing that names `pool` with an auction is refused in words.
- `per_member` billing stays refused: the pool's own price is one rate, and the members' frozen rates come with it.
- `report_id` names the **day**, and is the same in every version of it, as FR-009 keys it. Each version has a row of its
  own, which its draws, slices and reversals point at. The Gauzy connector (Feature 041) relies on it to take minutes off
  a worker whom a correction no longer names.
- A sale of another workspace and one that does not exist get the same `404 unknown_slot`, so the answer never says
  which sales exist.
- A report on a sale whose buyer has reported a problem is `422 pool_frozen`, and neither its payouts nor its expiry run
  until staff have decided.
- A correction is accepted until the pool's last day, also of a pool that was used up, which opens again. After the last
  day it is `422 pool_expired`.
- What a correction takes back of a part already sent is kept back from the next transfers of the same seller, in as many
  steps as it takes, each an `adjustment` line.
- Minutes that are worth less than a cent are drawn, and the cent is in the part that reaches it.
- A trial of a pool listing is a pool of its own (Feature 040 US5), written by the trial's booking with no price. Reports
  draw it like any other, and its parts are worth nothing, so nothing is paid or taken back for them.
- The money-back is decided `EVER_NOW_REFUND_REPORT_WAIT` minutes after the request (60 by default), or as soon as a
  report that names the sale arrives. Asking twice is asking once, and the answer is `202` with `decided_by`.
- Minutes that only a provisional report names are of a day that is not closed. They stay while the rest goes back; the
  day's final version uses them, and what it leaves, or all of them two days after the request was due, goes back too.
  So one request can end in two refunds, each with its own movement.
- A pool nobody has drawn from that has not started is cancelled, not returned: `422 cancel_instead`, because a
  cancellation gives back the whole payment of any purchase, the first or not.
- A buyer can report a problem from the start of a pool until its end, and not only after it: the pool is used over weeks
  and its seller is paid as it goes. An upheld report returns the undrawn value and every part that was not sent to the
  seller; what was sent stays. `escrow.resolved` says how much in `refunded_minor`. When all of it was sent, staff are
  told there is nothing left to return and nothing changes.
- How much of a purchase was used is private to its buyer and its seller (FR-025), so it is on
  `GET /v1/my/purchases/{slot_id}/usage`, on the buyer's overview and on the workspace's read-backs, and not on
  `GET /v1/slots/{id}`, which takes no credential.
- `GET /v1/seller-workspace/usage-reports` answers a credential with `usage.write` or with `payouts.read`.
- FR-028's exemption lists each file that says how many minutes of a pool are left, with how often it does. One use more
  or fewer there fails the gate, as any use elsewhere does.

**Rulings** ([register](../../docs/decisions/rulings.md)): **D123** — a sold slot or block of N hours is a pool of N × 60 minutes with `expires_at`,
drawn down by Ever Ops's daily usage reports against the sale's `slot_id`; Ever Now settles the seller of record
**per usage report**, not at slot end + 48–72 h; the billing increment is 6 minutes, rounded to the nearest, per
instance per day; the 30-day money-back covers **unused hours of the first block only**, worked hours are never
refunded, quality disputes go to the seller's redo or Ever Now's dispute flow, and refunds run in Ever Now; a
"Billed as a team" day is the union of the members' activity, to the nearest 6 minutes; validity and breakage are
Ever Now's, per listing, and Ever Ops mirrors `expires_at`. Ever Now pays the seller of record (D120). D123
amends D89. The report body is the one Ever Ops's metering sends.

## Evidence labels

**CONFIRMED** (in the code) · **PRODUCT LAW** (a filed `D…` ruling) ·
**PROPOSED** (this spec's shape) · **APPROVAL GATE ✓** (built on a default; every default is taken) · **OPEN** (settled by the
stated default unless decided otherwise).

## Problem statement

An operated agent's 20-hour block is not 20 consecutive hours: Ever Ops runs the agent over days or weeks,
meters the minutes the agent worked, and needs Ever Now — the commerce master — to draw them from what the
buyer paid, pay the seller as the work is delivered, refund the unused part of a first block within 30 days,
and let the rest expire. Ever Now as built sells blocks of wall-clock time and forbids exactly this:

- **D89 is law**: "There is NO metered settlement at MVP: the block is the unit, and unused time is never
  refunded"; it withdrew D53 §2's per-minute mode, and its correlation 2 reads "There are no partial refunds
  anywhere in Ever Now." PRODUCT LAW.
- **CI enforces D89**: `tools/check-feature024-d89.mjs` (run by `tools/preflight.sh`) fails on
  `pricing_mode`, metered-settlement names, remaining/consumed/used-minute state and partial-use refunds in
  source, schemas, OpenAPI, MCP, SDK and runtime files. CONFIRMED.
- **A sale is one wall-clock slot.** `p_auction.slot (id, seller, buyer, amount_minor, currency, start_at,
  end_at, status, release_state, capture_ref, charged_minor, transfer_key, transferred_at, settled_at, …)`;
  it settles once (at sale, or at escrow release) and transfers once at `slot.end + release_window` plus the
  seller's tier guard (`service::transfer_due`, D92, D3). `transfer_key` is **write-once**: one transfer per
  sale. CONFIRMED.
- **Hours sold are wall-clock**: the boards' `seconds_sold` is `SUM(end_at − start_at)` over `done` slots
  (`crates/plugins/auction/src/store.rs`). A 30-day validity window would count as 30 days sold. CONFIRMED.
- **The money vocabulary already has tranches.** `MoneyCommand::Transfer {payee, amount, source_capture,
  idempotency_key}` names its source capture precisely so D1 can pay "many transfers against one capture";
  `MoneyCommand::Refund` takes a partial amount; `money.settle_reversed` exists as a compensating entry; the
  fake rail exercises tranches (`crates/plugins/payments-fake/src/lib.rs`). `crates/core/src/money.rs` notes
  that a pro-rata tranche "must state its own rounding". CONFIRMED.
- **`Settle` is all-or-nothing**: `map_settle` allocates one capture once, cross-checking `charged − bid`
  against the buyer schedule's band (D115) — a one-cent slice would fail that check. The seller fee is
  priced at settlement from the seller's month (D115). CONFIRMED.
- **No external meter input** exists: no route accepts minutes from anyone. CONFIRMED.
- **Constitution III** already names the north star this moves toward: *"Accrue continuously; settle
  periodically — and the interval is a parameter … nothing may assume a slot settles exactly once at its
  end."* D89 deferred it; D123 brings a bounded form forward for pool listings only.

## Scope and ownership

### Owned by Feature 039

- The listing attribute **`settlement = pool`**, the **minute pool** created by every sale on such a listing,
  its validity, expiry and closing.
- The **usage-report API** (`usage.write`), its versions and corrections, and its acknowledgement.
- **Settlement per accepted report** (slices), their transfers and `payout.paid` lines of kind `usage`.
- The **money-back** refund of unused first-block minutes, pool **disputes**, and the read-back and buyer views
  of a pool.
- The amendment of the **D89 absence gate** for these surfaces.

### Imported ownership

- **Feature 034** owns the workspace, the credential and its `usage.write` scope, operator windows and
  the sales read-back route; **Feature 033** owns `time.slot_won` (`settlement`, `pool_id`,
  `pool_minutes`, `expires_at`, `first_purchase`), `money.refund_*` seller copies (reason `money_back`,
  `minutes_refunded`) and `payout.paid`; **Feature 037** owns what is sold (list price, offers,
  `billing_mode`, member rates); **Feature 040** owns the trial pool's fee; **Feature 041** reads accepted report
  versions.

### Out of scope

- Real-time or per-millisecond settlement (D28 stays the north star; D30's rails).
- Buyer-side metering, overage billing (overage minutes are recorded, never charged), subscriptions.
- Any change to block (non-pool) sales: Feature 037's block settlement and every auction sale stay D89's.

## Rulings this spec cites or amends

| Ruling | What it says | This spec | Cites / amends |
|---|---|---|---|
| **D89** rule 1, consequence (no `pricing_mode`) | The block is the unit; no metered settlement | For `settlement = pool` listings only, the buyer still pays the whole block up front, once, but the **seller is settled per reported minute**; no `pricing_mode` exists | **Amends ✓ D123** — filed as D123 |
| **D89** rule 2, correlation 2 | No refunds for unused time; no partial refunds anywhere | **Unused minutes of a buyer's first pool purchase from a seller are refunded within 30 days** (the money-back ruling); every other unused minute is settled to the seller at expiry, never refunded | **Amends** (D123) for the expiry default |
| D3, D72 2.5, D92 | Transfer after the refusal window plus the tier guard ("slot end + 48–72 h" for tier 0) | A slice transfers 24 h after its report is accepted plus the seller's tier guard | **Amends ✓ D123** (the clock, not the guard) |
| D1 | Long slots paid in tranches against one capture | The mechanism, driven by reported minutes instead of the calendar | Cites |
| D115, D72 2.6 | Buyer fee frozen at checkout; seller fee at each settlement by its month; fees round up | Buyer fee allocated pro rata across slices; seller fee priced per slice, rounded up per slice | Cites |
| D40, D76, D78 | Escrow covers non-delivery only; refusal and appeals | A pool dispute freezes further slices; quality is never arbitrated | Cites |
| D74 2.10 | Free cancellation before the start | A pool with nothing drawn is refunded whole | Cites |
| D86 | Buyer contact after the capture | Unchanged; reports carry no buyer data | Cites |
| D54, D57, D114 | Board hours and earnings, counted | A pool sale counts its drawn minutes, not its validity window | Cites |
| D13, D70 | Outbox in the transaction; plugin-owned migrations | Pools and reports live in the auction plugin beside the sale | Cites |
| Constitution III | Accrue continuously; settle periodically | Applied to pool listings | Cites |
| D123, money-back, D120, D125 | See header | Implemented here | PRODUCT LAW (D123) |

## Concepts

- **Pool listing** — a listing whose `settlement = pool`. Only a workspace-owned account may choose it (its
  minutes come from a workspace credential).
- **Pool** — what a sale on a pool listing becomes: the price paid (ex buyer fee) and the minutes it buys,
  valid from the scheduled start to `expires_at`.
- **Usage report** — one engagement's billable minutes for one billing day, drawn from one or more pools,
  in versions.
- **Slice** — the settlement of one accepted report version's minutes against one pool.
- **First purchase** — the buyer's first pool sale from the same workspace (the same seller, when it has no
  workspace).

## User scenarios and acceptance

### User Story 1 — A 10-hour block is drawn down and paid out day by day (Priority: P1, PRODUCT LAW D123)

**Independent test**: Stripe TEST, a workspace account with a $29/h pool listing (Feature 037), a buyer, a
workspace credential with `usage.write`.

**Acceptance scenarios**:

1. **Given** a 10-hour purchase ($290.00 + $14.50 buyer fee), **Then** one capture of $304.50, a pool of 600
   minutes with `expires_at` = scheduled start + the listing's validity, `time.slot_won` with `settlement:
   pool`, and **no settlement yet**.
2. **When** Ever Ops posts five final daily reports of 120 minutes, **Then** five slices settle $58.00 each with
   $2.90 of the buyer fee and the seller fee of each slice, each transfers 24 h after its report plus the tier
   guard, and each transfer publishes `payout.paid` with a `usage` line naming `slot_id` and `report_id`.
3. **When** the pool is exhausted, **Then** the slices sum exactly to the capture (remainder test), the pool
   is `closed`, and `time.slot_ended` fires.
4. **Given** the boards, **Then** the seller's hours sold grow by the drawn minutes (10 h), never by the
   validity window (control: a block sale counts its slot length).

### User Story 2 — Corrections and idempotency (Priority: P1)

**Acceptance scenarios**:

1. **Given** version 1 of a day at 120 minutes, **When** version 2 arrives with `previous_minutes: 120` and
   `minutes: 138`, **Then** one slice of 18 minutes settles; re-posting either version with the same key and
   body returns the same acknowledgement and moves no money.
2. **Given** version 3 skipping 2, or `previous_minutes` ≠ the last accepted minutes, **Then** `409
   version_conflict`; **Given** a known key with a different body, **Then** `409 idempotency_mismatch`.
3. **Given** a correction down (138 → 126), **Then** 12 minutes return to the pool and their slice value is
   reversed: from the seller's untransferred balance when there is one, else as an `adjustment` line netted
   from the seller's next transfer.

### User Story 3 — Bounds of a pool (Priority: P1)

**Acceptance scenarios**:

1. **Given** 30 minutes left, **When** a report draws 60, **Then** `422 pool_exhausted` naming the 30 that
   remain; the report may be re-posted with 30 drawn and 30 as `overage_minutes`, which are recorded and
   never settled.
2. **Given** `expires_at` has passed, **Then** `422 pool_expired`; at `expires_at` the remainder is settled to
   the seller of record (the D123 default) and the pool is `expired`.
3. **Given** a slot of another workspace, an unknown slot, or a block (non-pool) sale, **Then** `404`
   (no existence oracle), `422 unknown_slot` and `422 not_a_pool` respectively.

### User Story 4 — Money-back on a first block (Priority: P1)

**Acceptance scenarios**:

1. **Given** a buyer's first 20-hour pool purchase from Northwind Studio with 11 hours drawn, **When** the buyer asks
   for their money back within 30 days, **Then** Ever Now waits up to `EVER_NOW_REFUND_REPORT_WAIT` for a fresher
   report, refunds exactly 9 hours of price and the matching share of the buyer fee, closes the pool as
   `refunded`, and publishes `money.refund_started` / `_settled` with `slot_id`, `reason: money_back` and
   `minutes_refunded: 540` to the buyer and to the workspace.
2. **Given** the buyer's second purchase from the same workspace, or day 31, **Then** the request is refused
   with the reason ("the 30-day money-back covers unused hours of your first block only"), and nothing moves.
3. **Given** a pool with nothing drawn and a start still ahead, **Then** the free cancellation (D74 2.10)
   refunds it whole, first purchase or not.

### User Story 5 — Disputes (Priority: P2)

1. **Given** a buyer reports non-delivery on a pool sale (D40), **Then** further slices freeze; **upheld** →
   the undrawn remainder and the settled-but-untransferred slices are refunded and `escrow.resolved`
   reports `refunded`; **rejected** → slicing resumes. A complaint about quality is routed to the seller's
   redo remedy, never decided by Ever Now (D40, D35).

### User Story 6 — Per-member and team-rate pools (Priority: P2)

1. **Given** a `team_rate` team ($85/h), **When** a day reports 240 `team_minutes` (the union of members'
   activity, nearest 6 minutes, D123), **Then** 240 minutes are drawn at $85/h.
2. **Given** a `per_member` team (members $29, $39, $19), **When** a day reports `member_minutes` of 120, 60
   and 0, **Then** the pool's value is drawn by $58.00 + $39.00, the idle member costs nothing, and the
   acknowledgement states the value remaining.

### User Story 7 — The buyer sees the pool (Priority: P2)

1. **Given** a buyer's purchase page in Ever Now, **Then** it shows hours bought, drawn, refunded and
   remaining, `expires_at`, the money-back state, and each day's accepted minutes — the commerce master's
   record that Ever Ops's "buy more on Ever Now" link points back to.

### Edge cases

- **Reports for several pools in one day** (an old pool runs out, a top-up begins): `drawn_from[]` names each
  slot; each is validated and sliced separately; the earliest-expiring pool must be drawn first (`422
  draw_order` otherwise).
- **A report arriving after the money-back refund**: minutes already refunded cannot be drawn (`422
  pool_refunded`); the refund was decided on the minutes acknowledged when it was taken.
- **A self-hosted Ever Ops that stops reporting**: nothing settles until `expires_at`; then the remainder settles
  to the seller (OP-039-3), and the buyer's first-block money-back stays available for its 30 days.
- **A provisional report**: recorded, never settled; used only as the freshest evidence for a money-back.
- **Currency**: a pool settles in its sale's currency only (D72).
- **A trial pool (Feature 040)**: minutes are drawn and capped, but there are no slices — the fee was settled at
  payment; the remainder simply expires.

## Functional requirements

### A. Pool listings and pools (PRODUCT LAW D123)

- **FR-001** (PROPOSED) An auction-plugin migration MUST add to `p_auction.listing`: `settlement TEXT NOT NULL
  DEFAULT 'block' CHECK (settlement IN ('block','pool'))` and `pool_validity_days INT NOT NULL DEFAULT 90 CHECK
  (pool_validity_days BETWEEN 30 AND 365)`. Existing listings stay `block`, byte for byte.
- **FR-002** `settlement = pool` MUST be refused for an account with no workspace ("pool settlement needs a
  workspace that reports usage"); the rule reads the account's workspace, never `kind` or `managed_by` (D50 §1).
  A pool listing MUST NOT also be an escrow listing (D40's release gate): a pool already pays only for reported
  work, so the combination is refused in words ("pool sales are already paid after the work is reported").
- **FR-003** (PROPOSED) `p_auction.pool (id ULID PK, slot_id TEXT UNIQUE NOT NULL REFERENCES
  p_auction.slot(id), seller, workspace_id, buyer, capture_ref, currency, price_minor, buyer_fee_minor, unit
  CHECK (unit IN ('instance_minutes','team_minutes','member_minutes','human_minutes')), minutes_total, rates
  JSONB NULL (per member, frozen at sale), drawn_minutes, drawn_value_minor, refunded_minor, starts_at,
  expires_at, first_purchase BOOLEAN NOT NULL, expiry_rule TEXT NOT NULL DEFAULT 'settle_to_seller' CHECK
  (expiry_rule IN ('settle_to_seller')), status CHECK (status IN ('active','frozen','refunded','expired',
  'closed')), created_at, closed_at)` MUST be written **in the transaction of the sale** for every sale on a
  pool listing (fixed-price purchase, auction win, trial).
- **FR-004** A pool sale MUST NOT settle at sale: the capture stays the buyer's obligation (`payable`) until
  slices, refunds or expiry allocate it. Its slot row MUST have `start_at` = the scheduled start and `end_at` =
  `expires_at`, moved to the close instant when the pool closes early; it MUST NOT advance the listing's queue
  or lanes beyond the start (capacity is Feature 034's operator windows).
- **FR-005** `expires_at` MUST be `starts_at + pool_validity_days` (trial pools: Feature 040's 30 days from the
  scheduled start); Ever Ops mirrors it from `time.slot_won` and the acknowledgement (D123).
- **FR-006** `first_purchase` MUST be true when the buyer has no earlier pool sale from any account of the same
  workspace (or from the same seller, with no workspace), refunded ones included.

### B. The usage-report API

- **FR-007** `POST /v1/seller-workspace/usage-reports` (scope `usage.write`, Feature 034) MUST accept the body
  of Ever Ops's metering spec §10.2 with `slot_id` in place of `order_id`: `{idempotency_key, workspace_id,
  engagement_ref, profile_handle, billing_day, billing_tz, status (provisional | final), version,
  previous_minutes, minutes, unit, by_instance[] {instance_ref, minutes}, by_member[] {member_handle | position,
  minutes}, drawn_from[] {slot_id, minutes}, trial_minutes, overage_minutes, work_summary (≤ 200)}`, rejecting
  unknown fields (`422`).
- **FR-008** Validation, each refused in words and before any write: the workspace owns `profile_handle` and
  every `slot_id` (`404` otherwise); every slot is a pool of that profile (`422 not_a_pool`); `minutes =
  Σ drawn_from.minutes + overage_minutes`; `by_instance` / `by_member` sum to `minutes`; units match the pool;
  `instance_minutes`, `team_minutes` and `member_minutes` entries are multiples of 6 (D123 — Ever Now never
  re-rounds); the earliest-expiring active pool is drawn first.
- **FR-009** Versions: a report is keyed by `(workspace_id, engagement_ref, profile_handle, billing_day)`;
  `version` MUST be the last accepted final version + 1 and `previous_minutes` its minutes (`409
  version_conflict`); the same `idempotency_key` with the same body MUST return the stored acknowledgement;
  with a different body, `409 idempotency_mismatch`. Provisional reports are stored (latest per key) and never
  settled.
- **FR-010** Bounds: a draw above a pool's remainder is refused `422 pool_exhausted` with the remainder
  stated; a draw on an expired, refunded or frozen pool `422 pool_expired` / `pool_refunded` / `pool_frozen`.
  Nothing is settled for an overage.
- **FR-011** The acknowledgement (`202`) MUST be `{report_id, version, status: accepted |
  provisional_recorded, acknowledged_at, pools: [{slot_id, minutes_total, drawn_minutes, value_remaining_minor,
  expires_at, status}], slices: [{slot_id, minutes, amount_minor, buyer_fee_minor, currency}]}`.
- **FR-012** Rate limit per workspace (configuration): 600 reports per minute; `429` with `Retry-After`.

### C. Settlement per report (PRODUCT LAW D123)

- **FR-013** (PROPOSED) The core MUST gain `MoneyCommand::SettleSlice {capture_id, payer, payee, price_slice,
  buyer_fee_slice, idempotency_key}` and `MoneyCommand::ReverseSlice {…}`: a slice debits `payable:{buyer}` by
  `price_slice + buyer_fee_slice`, credits `seller:{account}` the price slice less the seller fee, and credits
  the two fee accounts; the seller fee is priced by the applier from the seller's month (D115), rounded up per
  slice (D72 2.6). The applier, not a plugin, prices it (constitution III).
- **FR-014** Rounding MUST be cumulative so slices sum exactly: after each draw, with `f` = the fraction of the
  pool drawn so far as an exact rational (single-rate units: `drawn_minutes / minutes_total`; `per_member`:
  `Σ member minutes × member rate / price`), `settled_price_to_date = floor(price_minor × f)` and
  `settled_fee_to_date = floor(buyer_fee_minor × f)`; the slice is the difference from the previous totals;
  the slice that closes the pool takes the exact remainder. The rule is written into
  `crates/core/src/money.rs` as the pro-rata tranche rounding the module asks for.
- **FR-015** Each accepted final version MUST create one slice per drawn pool in the transaction that accepts
  it (domain change, ledger entry and outbox row together, D13); a correction down creates a `ReverseSlice`
  for the returned minutes.
- **FR-016** A slice MUST be transferred by a `Transfer` tranche against the pool's capture, due 24 hours after
  the report was accepted plus the seller's tier guard (D3 tiers; D91 instant payouts unchanged), each with its
  own transfer key in `p_auction.pool_slice (id, pool_id, report_id, version, minutes, price_minor,
  buyer_fee_minor, settled_at, transfer_key UNIQUE, transferred_at)`. A reversed slice that was already
  transferred is netted from the seller's next transfer as an `adjustment` line. The slot-level transfer job
  (`service::transfer_due`) and the slot's write-once `transfer_key` MUST skip pool sales.
- **FR-017** Every transfer MUST publish `payout.paid` (Feature 033 FR-016) with lines of kind `usage` (`slot_id`,
  `report_id`, `minutes`, amount) and `adjustment`, summing to the amount.
- **FR-018** Seller volume for D115's tiers counts settled slices in their settlement month; buyer volume is
  unchanged (the price at checkout).

### D. Expiry, money-back, cancellation, disputes

- **FR-019** At `expires_at` a job MUST settle the remainder of an active pool to the seller of record as a
  final slice (`expiry_rule = settle_to_seller`, the D123 default) and mark it `expired`; a trial pool's
  remainder simply expires (no money).
- **FR-020** (money-back ruling) `POST /v1/my/purchases/{slot_id}/money-back` (session only, the buyer) MUST
  refund, for a pool with `first_purchase = true` within 30 days of the sale, the undrawn value and the matching
  share of the buyer fee as one partial `Refund`; before deciding it MUST wait up to `EVER_NOW_REFUND_REPORT_WAIT`
  (default 1 h) for a report newer than the request, then decide on the minutes acknowledged; the pool becomes
  `refunded`; Feature 033's refund copies carry `reason: money_back` and `minutes_refunded`. Every other request
  is refused with the rule's sentence.
- **FR-021** Cancellation before the start (D74 2.10) of a pool with nothing drawn MUST refund the whole capture,
  first purchase or not.
- **FR-022** A non-delivery dispute (D40) on a pool sale MUST freeze it (`frozen`); staff resolution (D76, D78
  flow): upheld → refund the undrawn value and reverse the settled-but-untransferred slices; rejected → resume.
  Card chargebacks keep the existing manual flow (D72 2.2).
- **FR-023** Invariant, tested on every path: `Σ slices − Σ reversals + Σ refunds = the capture` when a pool
  closes, to the cent.

### E. Read-backs, buyer view, boards

- **FR-024** `GET /v1/seller-workspace/slots/{id}` (Feature 034 FR-044) MUST add the pool, its accepted report
  versions, slices, reversals and refunds; `GET /v1/seller-workspace/usage-reports?since=` MUST page accepted
  versions in commit order.
- **FR-024a** Each accepted **final** version MUST publish `usage.accepted` on `seller/{handle}` in its acceptance
  transaction (D13): `{schema_version, report_id, version, previous_minutes, minutes, unit, billing_day,
  billing_tz, engagement_ref, by_instance[], by_member[], drawn_from[], work_summary}`, registered in Feature
  033's catalogue with an **empty** public allowlist. It is the input of the Gauzy connector (Feature 041) and lets a workspace endpoint confirm acceptance asynchronously.
- **FR-025** The buyer's purchase page MUST show hours bought, drawn, refunded and remaining, `expires_at`, the
  money-back state, and per-day accepted minutes with `work_summary` as plain escaped text (private to the
  buyer and the seller; never on a public surface).
- **FR-026** The boards' hours sold (`seller_stats`) MUST count a pool sale's drawn minutes, never its
  validity window; earnings come from the ledger as today.
- **FR-027** The checkout of a pool listing MUST replace D89's line with: "Unused hours of your first block are
  refundable within 30 days. Unused hours expire on <date> and are paid to the seller." (D89's list of
  checkout obligations, amended).

### F. The D89 gate and documentation

- **FR-028** In the same change that files the D123 ruling, `tools/check-feature024-d89.mjs` MUST gain an
  explicit, counted exemption for this feature's pool surfaces naming the filed ruling; the gate's self-test MUST still fail on the
  same vocabulary anywhere else. Fields MUST NOT be renamed to slip past the gate's patterns.
- **FR-029** `docs/product/money-and-fees.md` and `slots-and-pricing.md`, the Terms (§5.3, §8.2) and the
  Refunds policy drafts (spec 012, D112) MUST state the pool rules and the first-block money-back.

## Key entities

| Entity | Home | Key fields |
|---|---|---|
| Listing (extended) | auction plugin | `settlement`, `pool_validity_days` |
| Pool | auction plugin | slot, price, buyer fee, unit, minutes, rates, drawn, refunded, validity, first purchase, status |
| Usage report version | auction plugin | key, version, minutes, by instance / member, drawn from, status, idempotency key |
| Pool slice | auction plugin | report, minutes, price, buyer fee, settled, transfer key |
| Money commands | core | `SettleSlice`, `ReverseSlice` |

## Success criteria

- **SC-001** A 10-hour pool with five daily reports of 120 minutes settles five slices that sum exactly to the
  capture at close.
- **SC-002** Version 2 of a day settles only its delta once; every replay is a no-op with the same ack.
- **SC-003** Minutes beyond the pool are refused; nothing is settled for an overage.
- **SC-004** Money-back on a first 20-hour block with 11 hours drawn refunds exactly 9 hours plus the matching
  buyer fee; a second block's request is refused.
- **SC-005** `payout.paid` lines reconcile with `GET /payouts` and the accepted reports to the cent.
- **SC-006** At `expires_at` the remainder settles to the seller; a trial pool shows no settlement lines.
- **SC-007** The D89 gate passes with the counted exemption and its self-test still fails elsewhere.

## Acceptance tests (with known-good controls)

| # | Test | Control |
|---|---|---|
| A1 | Five 120-minute reports → five $58.00 slices; Σ = capture at close | A fixture rounding each slice independently drifts and fails the remainder test |
| A2 | v2 (120 → 138) settles 18 minutes once | Re-posting v1 or v2 moves nothing; v3 without v2 → `409` |
| A3 | Correction down reverses 12 minutes' value | A reversal after transfer appears as an `adjustment` line |
| A4 | Draw beyond the pool → `422 pool_exhausted`, nothing settled | A draw of exactly the remainder closes the pool |
| A5 | Money-back on first block refunds undrawn value + fee share | Second purchase from the same workspace → refused |
| A6 | Expiry settles the remainder to the seller | A trial pool's expiry posts no money |
| A7 | Board hours of a pool sale = drawn minutes | A block sale counts its slot length |
| A8 | Another workspace's slot → `404` | The owning workspace → `202` |
| A9 | Dispute freezes slices; upheld refunds the remainder | Rejected dispute resumes slicing |
| A10 | Concurrent reports drawing the same pool never over-draw (row lock) | Serial reports draw the same totals |

All on real Postgres with ledger, idempotency and concurrency tests (constitution VII); E2E on Stripe TEST
for capture → slices → transfers → money-back.

## Plugin surface

- **Core** (`crates/core`, `crates/plugin-host`): `SettleSlice`, `ReverseSlice`, the cumulative rounding rule.
- **Auction plugin**: `settlement`, pools, report versions, slices, expiry and money-back decisions, disputes on
  pools, `seller_stats` for pools.
- **API composition**: the report route and reads (`usage.write`), the buyer's money-back route, the purchase
  page data, `EVER_NOW_REFUND_REPORT_WAIT`.
- **Worker**: the expiry job, slice transfers, `payout.paid`.
- **Web**: the buyer's purchase page, the checkout line, the console's pool listing setting.
- **Tools**: the D89 gate's counted exemption.

## Open points (each with the default the build applies)

| # | Point | Default applied |
|---|---|---|
| OP-039-1 | **D123** — pools and per-report settlement for pool listings (amends D89 and the D3 / D92 clock) | **Taken (D123):** As specified |
| OP-039-2 | Slice transfer clock | 24 h after the accepted report plus the seller's tier guard |
| OP-039-3 | **Part of D123** — what happens to unused minutes at expiry | **Taken (D123):** Settled to the seller (`settle_to_seller`) |
| OP-039-4 | Default validity of a pool listing | 90 days (30–365 allowed); trials 30 days from the scheduled start (Feature 040) |
| OP-039-5 | "First block" scope | The buyer's first pool purchase from the same workspace (or seller) |
| OP-039-6 | Refund wait for a fresher report | `EVER_NOW_REFUND_REPORT_WAIT` = 1 h |
| OP-039-7 | Who may choose pool settlement | Workspace-owned accounts only (their minutes come from a workspace credential) |

## Design choices

1. **Pools are not a new `p_usage` schema.** They live in the **auction plugin** beside the sale,
   because the pool must be written in the sale's own transaction (D13) and plugins never depend on each other;
   a separate plugin could only create the pool after the fact.
2. **D53's per-minute mode does not apply**: D89 rules it out. This feature is an **amendment of D89** behind
   D123, scoped to pool listings, and keeps "no `pricing_mode`".
3. **CI's D89 absence gate** would fail the build of this feature, so FR-028 makes the exemption explicit and
   counted.
4. **A pool is not a wall-clock slot**: board hours, queue tails and `time.slot_ended` follow the pool (FR-004,
   FR-026).
5. **`Settle` cannot settle slices** (its D115 band check refuses small slices), so two core commands are added
   with a cumulative rounding rule (FR-013, FR-014).
6. **Seller fee on slices follows D115** (by settlement month, marginal, rounded up per slice), not D32.

## Assumptions and dependencies

- Depends on Feature 034 (workspace, `usage.write`, read-back) and fills Feature 033's pool fields;
  sells what Feature 037 lists. Feeds Feature 041 (Gauzy) and holds Feature 040's trial pool.
- **D123** is filed (D123) before the plan; needs **D120** for the hosted Ever Ops payee's
  entity before real payouts to hosted Ever Ops.

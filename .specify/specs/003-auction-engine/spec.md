# Feature Specification: The auction engine

**Status**: Draft — awaiting approval (constitution principle VI)

**Input**: Ruling **D42** (buying time *is* the MVP, so this ships at launch). Mechanics from research
the auction research; every parameter below traces to a ruling rather than to a preference.

---

## What this is

The plugin that decides **who wins a seller's next slot and at what price**. It is the product's
central mechanism and, per D21.1, explicitly **a plugin** — because a ruling could change how
it clears, and something a ruling can change is never core.

It decides. It never moves money: it returns `Effects`, and `crates/plugin-host` applies them
(spec 002). That inversion is what makes the whole engine testable without a database, a gateway or
a runtime — **call the function, assert on the effects** — and it is why the acceptance scenarios
below are mostly pure.

---

## The rules it implements, each traced to its ruling

| Rule | Ruling |
|---|---|
| One slot in play at a time; the auction for the *next* slot closes when the current slot ends | auction research, product brief |
| Highest bid wins. Always. No pre-emption cap, no long-slot surcharge | **D49** |
| A bid is committed money — binding *because* it is prepaid | **D1** |
| Hour/day use the **hold lane**; week/month use the **capture lane** | **D1** |
| **Sub-hour blocks (15/30 min) have no lane yet** — D1s axis is duration, the operative axis is value. ⚠️ **Open** | D1 vs D53 |
| Losing bids are returned **in full**, every time | **D1**, C1 |
| Floor = the last won bid (the ratchet); a seller may reset it, never below a committed bid | **D9** |
| Soft close: the auction cannot end while a leading bid is younger than `Q`, capped at `E_max` | auction research |
| Lead time ≤ the slot's own duration, then advanced to working hours | **D36** |
| A sale must clear the **$5 minimum** | **D50**, revalued by **D55** |
| Blocks come from the fixed preset ladder; nothing below six minutes (`T_min`, a mechanism limit no rail improves) | **D50**, `ever_now_core::SlotPreset` |
| **Humans sell from 15 minutes**, and may price flat **or per minute** — the latter is metered settlement against a prepaid cap | **D53** |
| Boards are **segmented by market**; the auction itself is not | **D54** |
| Every purchase surface shows the **concrete start and end datetime** | **D36**, ruled |
| Fees are 5% buyer + 10% seller, on top and deducted respectively | **D32** |
| A paused seller runs no auction | **D43** |
| Sellers below the ladder are listed and linked, not auctioned | **D47** |

---

## User Scenarios & Testing *(mandatory)*

### User Story 0 — The buyer sees the exact slot they are buying (Priority: P1)

**Ruled.** Every purchase surface carries the **concrete start and end
datetime**, computed across all three terms of the wait — auction close, the queue of slots already
sold, and lead time (D36).

**Why P1 and why first**: early research predicted that refunds and disputes would be *dominated by
scheduling* if buyers learn the real time after paying. Under D35 Ever Now guarantees the slot happens,
so that refund is Ever Now's to absorb. The disclosure is orders of magnitude cheaper than the dispute.

**Acceptance Scenarios**:

1. **Given** any purchase surface — bid sheet, buy-now, **the MCP tool response**, the API — **Then**
   the response carries an absolute start and end datetime. A relative phrase does not satisfy this,
   and an agent buyer must not be able to commit its operator's money to a slot whose timing it
   never received.
2. **Given** a seller with slots already sold, **Then** the datetime accounts for the **queue**, not
   only the lead time — the queue is usually the larger term and D36 bounds only the smaller one.
3. **Given** the slot later moves (the current winner paused under D43, or a slot ended early),
   **Then** the buyer is **notified**. The displayed datetime is a commitment made at purchase, and
   a silent correction is the failure this story exists to prevent.
4. **Control**: a purchase completed with no datetime in the response must fail the test. This is an
   absence assertion, so it needs the dirty case (principle VII).

---

### User Story 1 — Buy-now on an idle seller (Priority: P1)

Maria has sold nothing yet. Her floor is her initial rate × her block. Ben is the first buyer.

**Why P1**: it is the *only* path that works on an empty marketplace, so it is the first thing any
real user will do — and the cold-start research says most early sellers never see a second bidder.

**Acceptance Scenarios** (pure — no database):

1. **Given** an idle seller with floor $60 and an hour block, **When** Ben bids $60, **Then** he wins
   **immediately** and the effects are: a `Capture` for `$63` (bid + 5% buyer fee), a `Settle`, a
   `time.slot_won` event, and a job to open the next auction.
2. **Given** the same, **When** Ben bids **$59**, **Then** the bid is **rejected** — below floor —
   and the effects are **empty**. A rejected bid produces no partial state.
3. **Given** an idle seller whose rate × block is **below $5** (D55), **Then** no auction opens at all
   and the profile is listed-and-linked (D47). **This is refused at listing time, not at bid time**,
   so a buyer never reaches a checkout that cannot complete.

### User Story 2 — An ascending auction with an outbid (Priority: P1)

Maria's slot is running. The auction for her next slot is open.

**Acceptance Scenarios**:

1. **Given** a standing bid of $60, **When** Chidi bids $65 and D80's launch increment is met, **Then** Chidi
   leads, and the effects **release Ben's hold in full** and place a new hold for Chidi.
2. **Given** the same, **When** Chidi bids **$60**, **Then** it is rejected — a tie does not
   displace the incumbent, because the earlier bid was committed first.
3. **Given** an outbid, **Then** Ben's released amount **exactly equals** what was held. This is
   asserted on the effect, and separately on the ledger balance, because a release that reverses
   less than the hold is a defect this codebase has already had once.
4. **Given** the hold lane, **Then** a losing bidder is **never charged** — only the leader holds.

### User Story 3 — Close, and the ratchet (Priority: P1)

**Acceptance Scenarios**:

1. **Given** an auction closing with a standing bid of $120, **Then** the winner is captured,
   settled, the slot starts at **the actual close** plus lead time (D36), and a new auction opens.
2. **Given** that close, **Then** the seller's floor becomes **$120** (D9) — so the next auction
   starts where this one ended.
3. **Given** an auction closing with **no bids**, **Then** the seller returns to idle, buy-now
   becomes available again at the floor, and **no money moves**.
4. **Given** a seller who reset their floor mid-auction, **Then** the reset takes effect from the
   **next** auction and **never** below a bid already committed — a committed bidder cannot have the
   rules changed under them.
5. **Given** a seller who resets their floor **below the $5 minimum sale**, **Then** the reset is
   refused with the same answer the listing route gives, and nothing is stored. D55 replaced D9's
   "even $1": a floor the listing would refuse cannot arrive through the reset instead. A reset
   already stored under the minimum is **not applied** at the boundary — the floor in force stands —
   and the refusal is logged, never skipped silently. A reset in a currency other than the listing's
   is refused rather than converted (D72 §2).

### User Story 4 — Soft close defeats a snipe (Priority: P1)

**Acceptance Scenarios**:

1. **Given** a bid landing inside the quiet period `Q` before close, **Then** the close moves to
   `bid_time + Q`, capped at `scheduled_close + E_max`.
2. **Given** repeated late bids, **Then** the auction hard-closes at `E_max` with whatever bid then
   stands — and this cap is **disclosed on the auction page**, because an undisclosed cap is a
   sniping window rather than a circuit breaker.
3. **Given** the extension, **Then** the next slot's start slides by the same amount — slots are
   anchored to the actual close, never to a calendar boundary.

### User Story 5 — Two bids race (Priority: P1)

**Why P1**: the failure this prevents is two winners for one slot, which is unrecoverable in front
of a customer.

**Acceptance Scenarios** (these ones need real Postgres):

1. **Given** two bids arriving simultaneously for one slot, **Then** exactly one leads, the other is
   rejected or becomes a challenger, and **the ledger never shows two holds for the same slot**.
2. **Given** the same bid submitted twice with one idempotency key, **Then** the second returns the
   first's result and **no second hold exists**.
3. **Given** a close racing a last bid, **Then** the outcome is one of the two consistent states —
   never a captured winner *and* an unreleased challenger hold.

### User Story 6 — A paused seller (Priority: P2)

**Acceptance Scenarios**:

1. **Given** a seller who paused (D43), **Then** no auction opens and buy-now is unavailable — while
   the profile, rank and links stay live.
2. **Given** a seller who pauses **while an auction has committed bids**, **Then** the pause takes
   effect at the **next** auction boundary. Pausing must never escape an obligation a buyer has paid
   for.

---

## Requirements

### Functional

- **FR-1** The engine is a pure decision over `(auction state, bid, clock, policy)` returning
  `Effects`. **It performs nothing.**
- **FR-2** Every state transition is expressible as effects the host already knows how to apply
  (spec 002). If a transition needs a new effect kind, that is a spec change, not an implementation
  detail.
- **FR-3** Lane selection follows D1 from the **block**: hour/day hold, week/month capture.
- **FR-4** Every bid carries an idempotency key and is safe to retry.
- **FR-5** Auction parameters — `Q`, `E_max`, increments, lead defaults — are **configuration**,
  never literals, for the same reason fee rates are.
- **FR-6** The engine reads no `kind` field. Human and agent auctions are the same auction
  (**D50**); `kind` drives presets and disclosure elsewhere.

### Non-functional

- **NFR-1** The decision function is **pure and synchronous** — no I/O, no clock read (the clock is
  a parameter), no allocation in the common path.
- **NFR-2** Bid-path p95 within the performance budget, measured against the **100k seeded corpus** (D24),
  never an empty database.
- **NFR-3** **The synchronised daily close is the load case**, not a uniform arrival rate (D34) —
  and it must be modelled against the *measured* ledger write serialisation
  (`crates/ledger/tests/throughput.rs`), which is the real ceiling.

---

## Verification plan

Every check has a control that must fail (principle VII).

| Claim | Verified by | Control that must fail |
|---|---|---|
| Highest bid wins | Property test over random bid sequences | Introduce a tie-break favouring the later bid → red |
| A rejected bid changes nothing | Assert `Effects::none()` | Emit an event on rejection → red |
| Outbid releases exactly | Ledger balance returns to zero | Release 1¢ less → red |
| Ratchet raises the floor | Floor after close equals winning bid | Leave the floor unchanged → red |
| Soft close is bounded | Bid repeatedly at `close − 1s` | Remove the `E_max` cap → the test must not terminate, so assert a bound |
| No double-win under race | Concurrent bids against real Postgres | Drop the row lock → red |
| Idempotent retry | Same key twice, one hold | Ignore the key → red |
| Below-floor listing never auctions | A $5/hour seller with an hour block | Allow it → checkout would fail at the rail, so this must be caught at listing |
| A floor reset cannot go under the minimum sale | `PUT /floor` at $4.99 and $1 is 422 and stores nothing; a stored sub-minimum reset does not land at a lapse and is logged (`crates/api/tests/floor_reset_minimum.rs`) | Drop either guard → $1 is 204, or the floor after the lapse is $1 → red; $5.00 recorded and applied is the control |

**The property test is the important one.** "Highest bid wins" is a claim over *all* bid sequences,
and example tests only ever check the sequences someone thought of.

---

## Out of scope

- **The rank lane.** Different clearing, different cadence (D34), its own spec.
- **Sub-six-minute clearing.** Needs a periodic call auction rather than an ascending one; deferred
  with `T_min` (D50).
- **Escrow / "paid after work".** D40 pulls it forward, but it depends on this shipping first.
- **Year slots.** Phase 4 (D19).

## Open questions

1. **The daily-board close and the time auction share an instant.** D34's boards close daily for
   every tag; time auctions close when slots end. If both land at midnight UTC, the ledger's
   serialised write path takes both spikes at once. **Should the daily board close on a deliberately
   different schedule?** Recommendation: yes — offset it, because the cheapest fix to a thundering
   herd is to not schedule one.
2. **Resolved by D80 — the increment scales with price above a configured floor.** The launch
   default is 5% of the standing bid with a $5 floor: `$5 → $10`, `$60 → $65`, `$100 → $105`,
   and `$10,000 → $10,500`. The configuration shape remains FR-5.
3. **Confirm `E_max` is disclosed on the auction page** — the auction research says it should be, and it changes
   bidder behaviour, so it is a product decision rather than a UI detail.

# Feature Specification: Money model correction

**Status**: Draft — awaiting approval (constitution principle VI)

**Input**: The money-path defect audit (seven defects; the invariants that close them are in
`docs/architecture/ledger-and-money-path.md`, "Money-path invariants"), promoted to
MVP-blocking by ruling **D42** (buying time *is* the MVP, so the money path must work at launch),
plus three further defects (D8–D10), the first of them worse than any of the seven.

---

## Why this is not a refactor

Every item below is a case where **the ledger states something false about real money**. That is the
one failure the whole double-entry, hash-chained, append-only design exists to prevent, so these are
correctness bugs, not tidiness.

The ledger's sign convention, confirmed from `balance()`: postings are signed, **debit positive,
credit negative**, and `balance()` sums them. An account's *kind* (`asset` / `liability` / `revenue`
/ `expense`) says what the sign means.

---

## The defects, as the mappings actually behave today

### 🔴 D8 — **Ever Now's fee is never posted at all.**

The most serious of them.

`apply.rs` contains **no reference to any fee account**. `Money::split_rate` — written specifically
so that splitting a fee cannot create or destroy a cent — **has zero callers.** `fees:ever_now` appears
only in ledger unit tests.

**So the ledger cannot answer "how much has Ever Now earned".** D6/D32 define the entire revenue model
as 5% + 10%, and none of it reaches the books. A capture credits the *whole* amount to the payer's
obligation, so the fee is invisible and the seller appears owed 100% of the bid.

**Failure:** the accounts cannot produce a revenue figure, a payable figure, or a reconciliation.

### 🔴 D9 — **`payable:{payer}` is never discharged.**

`Capture` credits `payable:{payer}`, creating the obligation. **Nothing ever debits it.** Neither
`Transfer` nor `Refund` touches it.

**Failure:** the buyer-side obligation grows monotonically and for ever. After a slot is fully paid
out and closed, the books still say Ever Now owes the buyer the whole amount.

### 🔴 D10 — **`Transfer` moves the seller's liability the wrong way.**

`Transfer` **debits** `seller:{payee}` (a liability) without ever having credited it. A liability
debited from zero goes positive, which in this convention means the *seller owes Ever Now*.

**Failure:** the more a seller earns, the more the ledger says they owe. Paying a seller makes their
balance worse.

### Defect 7 (from the audit) — a failed refund posts as a success

`Refund` posts once, immediately, as though the money reached the buyer. Refunds are asynchronous and
**documented to fail** (expired or closed card). Nothing represents that.

**Failure:** the ledger claims a buyer was repaid while Ever Now still holds the money.

### Defect 4 (partial) — refunds are booked as an expense

`Refund` debits `refunds:issued` (an **expense**). A refund is not a cost of doing business; it is the
**discharge of an obligation** to the buyer.

**Failure:** operating expenses are overstated by the full value of every refund, and the buyer
obligation is never cleared (compounding D9).

### Defects 2, 3, 5, 6 (from the audit) — unchanged, and partly deferred

| # | Defect | Here? |
|---|---|---|
| 2 | `Transfer` cannot name its funding capture | ✅ **In scope** — Stripe requires it, and D1's pro-rata tranches (*n* transfers, one capture) are otherwise inexpressible |
| 3 | No `Payout` command | ✅ **In scope** — D3's ladder is unledgerable without it |
| 5 | Currency hardcoded to USD | ✅ **In scope** — and D50/D55 make it sharper: the **$5** minimum sale is a per-currency lookup, with less headroom over the rail's fixed cost than $10 had |
| 4 | Rail baked into the account key | ⛔ **Deferred** — needs the `PaymentRail` contract |
| 6 | `payer`/`payee` are rail identifiers | ⛔ **Deferred** — same reason |

---

## The corrected model

**One principle:** money is only ever *moved between obligations*, never created or destroyed. Every
mapping below discharges exactly what it should and touches nothing else.

### Accounts

| Key | Kind | Meaning |
|---|---|---|
| `rail:funds` | asset | Money held at the payment rail *(name is defect 4's placeholder; still one constant)* |
| `holds:pending:{payer}` | asset | Authorised, not captured |
| `holds:counterparty` | liability | Contra-account for holds |
| `payable:{payer}` | liability | Captured money not yet allocated to seller, fees or refund |
| `seller:{payee}` | liability | Owed to a seller, not yet paid out |
| `fees:ever_now` | revenue | **Ever Now's earned fee** |
| `refunds:pending` | liability | Refund committed, not yet confirmed by the rail |
| `refunds:issued` | liability | Refund confirmed |

### Mappings

| Command | Debit | Credit |
|---|---|---|
| `Hold` | `holds:pending:{payer}` | `holds:counterparty` |
| `ReleaseHold` | `holds:counterparty` | `holds:pending:{payer}` |
| `Capture` | `rail:funds` | `payable:{payer}` |
| **`Settle`** *(new)* | `payable:{payer}` | `seller:{payee}` **and** `fees:ever_now` |
| `Refund` | `payable:{payer}` | `refunds:pending` |
| **`RefundSettled`** *(new)* | `refunds:pending` | `refunds:issued` |
| **`RefundFailed`** *(new)* | `refunds:pending` | `payable:{payer}` |
| **`Payout`** *(new)* | `seller:{payee}` | `rail:funds` |

**`Settle` is the command that was missing** and it fixes D8, D9 and D10 together: it discharges the
buyer obligation, credits the seller what they are owed, and books Ever Now's fee — in **one balanced
entry**, using `Money::split_rate` so the split cannot create or destroy a cent.

`Transfer` is **retained but redefined** as `Settle`'s rail-side counterpart, carrying
`source_capture` (defect 2).

---

## User Scenarios & Testing *(mandatory)*

### User Story 1 — A completed sale leaves correct books (Priority: P1)

A buyer wins at $100. The seller is paid. Ever Now earns its fee.

**Acceptance Scenarios** (all assert on **balances**, never on entry counts — asserting an entry was
written is exactly what missed defect 1):

1. **Given** a capture of $105 and a settle, **Then** `payable:{payer}` is **0** — the obligation is
   discharged, not merely accompanied by a second entry.
2. **Then** `seller:{payee}` shows exactly **$90** owed.
3. **Then** `fees:ever_now` shows exactly **$15** earned (5% buyer + 10% seller on a $100 bid, D32).
4. **Then** `$90 + $15 = $105` exactly — **no cent created or destroyed**, verified by summing the
   entry's postings to zero *and* by comparing against the captured total.
5. **Given** a payout, **Then** `seller:{payee}` returns to **0** and `rail:funds` falls by $90.

### User Story 2 — A failed refund does not claim the buyer was paid (Priority: P1)

**Acceptance Scenarios**:

1. **Given** a refund that the rail later rejects, **When** `RefundFailed` is applied, **Then**
   `refunds:pending` is **0** and `payable:{payer}` is restored to its pre-refund value — the money
   is visibly still Ever Now's obligation.
2. **Given** a refund the rail confirms, **Then** `refunds:pending` is 0 and `refunds:issued` carries
   the amount.
3. **Given** a refund that has been *initiated only*, **Then** the books show it as **pending, never
   as issued** — a reader can tell the difference between committed and confirmed.

### User Story 3 — Long-slot tranches settle against one capture (Priority: P1)

D1 pays week/month/year slots in tranches: **one capture, many transfers**.

**Acceptance Scenarios**:

1. **Given** one $1,200 capture and 12 monthly tranches, **Then** each `Transfer` names the same
   `source_capture`, and after twelve, `payable:{payer}` is 0 and the seller has received exactly
   $1,080 with $180 in fees.
2. **Given** eleven tranches paid and a seller failure in month 12, **Then** the undisbursed balance
   is visible and refundable — which is D1's buyer-protection claim, now provable from the ledger.

### User Story 4 — Non-USD does not silently post into USD (Priority: P2)

**Acceptance Scenarios**:

1. **Given** a EUR capture, **Then** the accounts touched are EUR accounts and no USD account moves.
2. **Given** an attempt to post two currencies in one entry, **Then** it is **refused**, not netted.

---

## Requirements

- **FR-1** `Settle` exists, and a capture is not considered complete until it is applied.
- **FR-2** The fee split uses `Money::split_rate`. **`split_rate` must have callers in the money
  path** — a fee-safety helper with no callers is decoration.
- **FR-3** Refunds are two-phase: committed, then confirmed or failed.
- **FR-4** `Payout` exists and is what D3's trust ladder schedules.
- **FR-5** `Transfer` carries `source_capture`.
- **FR-6** Currency flows from the command; no literal `"USD"` or `Currency::Usd` in `apply.rs`.
- **NFR-1** Every new command is idempotent on its key, tested by double application.
- **NFR-2** `verify()` passes after every scenario — the chain stays intact.

---

## Verification plan

Each check has a **known-good control** that must fail (constitution principle VII).

| Claim | Verified by | Control that must fail |
|---|---|---|
| Obligation discharged | `payable` balance is 0 after settle | Remove the debit → balance non-zero, test red |
| Fee is booked | `fees:ever_now` equals the expected split | Post the fee to the wrong side → red |
| No cent created | seller + fees == captured | Replace `split_rate` with two independent roundings → red on odd amounts |
| Failed refund restores the obligation | `payable` returns to pre-refund value | Skip `RefundFailed` → red |
| Currency isolation | EUR entry touches no USD account | Force `Currency::Usd` → red |
| Chain intact | `verify()` after every scenario | Tamper one posting → red |

**Odd-amount fee test is mandatory**: split $0.01 and $33.33 three ways. This is where naive
rounding creates or destroys a cent, and it is the reason `split_rate` derives the second side by
subtraction.

---

## Out of scope

- Defects 4 and 6 (rail neutrality). They need the money-path audit's `PaymentRail` contract, and doing them here
  would mean a second migration over the same tables.
- Any change to the hash chain or its serialisation (see `crates/ledger/tests/throughput.rs` — the
  measured global write serialisation is real, but batching is the answer and it is not this spec).

## Open questions

1. **Is `fees:ever_now` one account or two** (buyer-side and seller-side separately)? Two makes D32's
   asymmetric 5%/10% directly auditable and would have made this defect visible sooner. My
   recommendation: **two**, `fees:ever_now:buyer` and `fees:ever_now:seller`.
2. **When is the fee earned** — at capture, or at settle? This is a revenue-recognition question with
   accounting consequences. My recommendation: **at settle**, because a captured-but-refunded bid was
   never revenue.
3. Confirm the deferral of defects 4 and 6 to the `PaymentRail` work.

---

## The D66/D72 dimensions (built)

Rulings **D66** and **D72** make two of this spec's deferrals non-optional. Both are schema-shaped
facts that are cheap on day one and unrecoverable later, so they are built together in migration
`20260830150000_ledger_entry_dimensions`:

1. **`ledger_entry.platform_entity` (D66)** — the legal entity that was merchant of record at the
   time, stored on every entry, required at construction (`NewEntry::new` takes a
   `PlatformEntity`), covered by the hash chain, and with **no database default** so a writer that
   forgets it fails loudly rather than inheriting current config.
2. **`ledger_entry.rail` (the money-path audit, closing this spec's deferred defect 4)** — the rail is a
   dimension on the entry; the funds account is rail-neutral (`rail:funds`). The database refuses
   an entry that posts to `rail:funds` without naming its rail.
3. **Posting currency must match its account (D72 §2)** — enforced by trigger at insert; mixing is
   a rejected write, never a converted one. `verify()` parses the stored currency rather than
   assuming USD (closing the last of defect 5).

The host passes these as a `MoneyScope { policy, platform_entity, rail }` — configuration read by
the host, never chosen by a plugin, and then **stored** so history stays true after the entity
switch or a second rail.

Guard tests, each with a control: `the_platform_entity_is_stored_and_has_no_default`,
`an_entry_posting_to_rail_funds_must_name_its_rail`,
`a_posting_whose_currency_disagrees_with_its_account_is_rejected` (all in
`crates/ledger/tests/integrity.rs`).

**Note on the hash format:** the entry hash covers `platform_entity` and `rail`. A change to what
the hash covers restarts development chains (the corpus truncates routinely); once a production
chain exists, such a change needs a versioned hash instead.

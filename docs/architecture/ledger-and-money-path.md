# The ledger and the money path

Money is `i64` minor units in Postgres with `rust_decimal` for intermediate arithmetic; `f64`
never touches money. A domain change, its ledger entry and its outbox row commit in **one
transaction** or not at all. `clippy::unwrap_used` is denied workspace-wide because a panic in
the money path is a financial event, not a crash (constitution III).

## The ledger ([`crates/ledger/src/lib.rs`](../../crates/ledger/src/lib.rs))

Every movement of money is an **entry** of **postings** that sum to zero. Nothing is edited or
deleted; a mistake is corrected by posting its reverse, so what was believed at each moment
survives alongside the correction.

| Guarantee | Enforced by |
|---|---|
| Append-only | Postgres triggers that raise on `UPDATE`/`DELETE` |
| Postings sum to zero | A **deferred** constraint trigger, checked at commit |
| One currency per entry | A deferred constraint trigger |
| History not silently altered | A hash chain, verified by `verify` (and `ever-now-admin verify-ledger` when it lands) |
| Replays post nothing twice | The `ledger_idempotency` claim table |

The database enforces the first three because ledger-writing code gets written many times by many
hands, and rules that live only in code eventually get missed. The hash chain is **detection, not
prevention** — the triggers prevent; the chain catches an alteration made around them.
`NewEntry::validate()` re-checks balance client-side only so the error arrives with the caller's
context instead of as a trigger message three layers down.

## Idempotency — the claim table

**Balance is not idempotency.** A replayed `Settle` would post a *second* perfectly balanced
four-leg entry — buyer's payable debited twice, seller credited twice, both fees booked twice —
**with every invariant green**, because a duplicate is itself balanced, the chain stays intact and
the deferred triggers are satisfied.

So every entry claims a row in the **`ledger_idempotency` table**
([`crates/db/migrations/20260830120000_ledger_idempotency.sql`](../../crates/db/migrations/20260830120000_ledger_idempotency.sql)),
written in the same transaction as the entry. Key = `(kind, reference)` — `kind` is part of the
key because references are not uniformly idempotency keys: `money.held` and `money.captured`
legitimately share a hold id. A replay returns the existing entry instead of writing a new one.
**If you add a money command, its key goes in that table or it is not idempotent.**

**Why not `CREATE UNIQUE INDEX ON ledger_entry (kind, reference)`**: a retroactive uniqueness
constraint on an append-only table is a migration that **fails on history**, because rows that
violate it *cannot be deleted* — correcting a ledger means posting a reversal. A claim table needs
no backfill and enforces the rule going forward; historical duplicates are a reconciliation
question, not something a schema change decides.

## `MoneyCommand` → postings

The vocabulary lives in T0 ([`crates/core/src/ports.rs`](../../crates/core/src/ports.rs)) so the
contract can *name* it without being able to *act* on it; the mapping lives in the host
([`crates/plugin-host/src/apply.rs`](../../crates/plugin-host/src/apply.rs)), the only code that
applies one, gated on `Capability::MoneyPropose`.

| Command | What it books |
|---|---|
| `Hold` / `ReleaseHold` | A contra-pair against `holds:counterparty` — an obligation, not a receipt. `ReleaseHold` carries payer **and amount**, so the reversal is exact by construction: a release with no amount would post a balanced zero-value entry and report success while reversing nothing |
| `Capture` | Real money at the rail; creates the buyer obligation `payable:{payer}`. A capture from a hold is **one four-leg entry** that also reverses the hold, because the two are one event and posted separately they can disagree |
| `Settle` | Discharges the buyer obligation, credits the seller their net and books *both* fees in **one balanced entry** — posted separately those three can disagree |
| `Transfer { source_capture }` | Settled money to a seller's balance; names the funding capture because allocated-funds transfers require it and D1's pro-rata tranches are *n* transfers against one capture |
| `Refund` → `RefundSettled` \| `RefundFailed` | Two-phase, because a rail-rejected refund (an expired card is a documented, expected outcome) must not leave the ledger claiming the buyer was repaid while Ever Now holds the money |
| `Payout` | Money actually leaving for a seller's bank — distinct from `Transfer` so undisbursed balances (which D1's refund protection draws on) stay visible; what D3's trust ladder schedules |

A seller's liability is a credit on `seller:{payee}`: `Settle` credits it and `Transfer` and
`Payout` debit it, so the more a seller earns, the more the books say Ever Now owes them.

**The fee schedule is a parameter, never a literal** — passed *to* the applier, because a plugin
that chose its own split could underpay Ever Now while balancing perfectly.
[`FeeSchedule`](../../crates/core/src/fees.rs) holds one marginal band per side (D115); the
`FeeSchedule::D115` constant is what a test or a database without `fee_schedule` rows starts from,
and deployments read the rows. The fee is rounded up once over the whole price (D72 §2.6), which
is the only convention where the two fees plus the net reconstruct the charge exactly.

Account constants worth knowing: `fees:ever_now:buyer` / `fees:ever_now:seller` are split so the
two sides' rates are directly auditable (a pooled figure would let a missing fee go unnoticed).
The funds account is `rail:funds` for every rail, and the entry records which rail moved the money
(`ledger_entry.rail`, covered by the hash).

## D68 — the ledger's own connection string

D68 rules `DATABASE_URL` and `LEDGER_DATABASE_URL` — a **code seam now**, a cluster split later.
Binding semantics: identical targets → one pool, one transaction, atomicity untouched;
**differing targets → the process refuses to start**, with an error naming the ruling — because
two connections cannot share a transaction, and a configuration that silently switches off
money-path atomicity would be discovered weeks later as a ledger that does not balance. The
available intermediate is the ledger in its **own schema with its own Postgres role** in the same
database. **Not built yet:** `LEDGER_DATABASE_URL` appears nowhere in the code, and the ledger
uses `DATABASE_URL`.

## D66 / D72 — `platform_entity` and currency, everywhere

- **D66:** the merchant of record is a configured value (`EVER_NOW_PLATFORM_ENTITY`). Every money
  row stores the platform entity in force *when it was written* — never inferred from current
  configuration. Receipts and Terms render the stored entity, versioned.
- **D72 (§2.4 amended):** **every stored money value carries its currency** — Postgres, ledger, API
  payloads, events, receipts. An account has a currency and a mismatched posting is a rejected
  write, never a converted one. USD-only settlement is the *posture*; the *schema* is
  multi-currency from the first migration. No implicit conversion anywhere. The D55 `$5` minimum
  is a **per-currency lookup, never a conversion**.

`ledger_entry.platform_entity` is required at construction (`NewEntry::new` takes a
`PlatformEntity`), has no database default, and is covered by the hash chain. Migration
`20260830150000_ledger_entry_dimensions` adds it together with the rail dimension, and enforces
D72 §2 in the database: a posting whose currency disagrees with its account is a rejected write.
The host applies money under a `MoneyScope` (the fee schedule, the platform entity and the rail),
and the API and the worker both build it from `EVER_NOW_RAIL` and `EVER_NOW_PLATFORM_ENTITY`, so entries they post
agree on the rail and the entity. Guard tests with controls live in
[`crates/ledger/tests/integrity.rs`](../../crates/ledger/tests/integrity.rs).

## The write ceiling — measured, not inferred

`post()` takes a transaction-scoped advisory lock and only then reads the chain tail, so **every
money write serialises against every other** — that is what stops two writers forking the hash
chain, and it is a global lock. Locking the tail row instead (`ORDER BY id DESC LIMIT 1 FOR
UPDATE`) forks the chain: the second writer waits on the old tail row, resumes on it, and two
entries then share one `prev_hash`.
[`crates/ledger/tests/throughput.rs`](../../crates/ledger/tests/throughput.rs) (release build,
local Docker Postgres 17, run with `--ignored`):

```text
 writers │ ledger op/s │ control op/s │  ratio
       1 │       102.1 │        274.3 │  2.69×
      32 │       102.2 │       1084.9 │ 10.62×
 scaling 1 → best concurrent:  ledger 1.31×   control 3.95×
```

The control (same transaction shape, no chain lock) proves the harness can produce concurrency;
only then does the ledger's flat line mean anything. **Quote the shape, never the absolute
number** (host-specific, latency-dominated). Consequence already ruled: the daily board close is
**deliberately offset** from time-auction closes so two spikes never land on the single file at
once (D74 §2.9 — the offset is configuration, and the day boundary stays midnight UTC while the
sweep runs at midnight + offset). Spec 003 NFR-3 makes the synchronised close *the* load case.

## D41 — `attestation_ref`, and why an append-only table could grow a column

D41 rules autonomous agent sellers in scope after the MVP and requires the **field** now, because
the ledger is append-only and adding one later is the expensive migration. So the column exists
(migration `20260905140000_ledger_attestation_ref`), the builder exists
(`NewEntry::with_attestation`), a blank value is refused rather than accepted as a synonym for
absence, and **nothing writes it** — which is the correct state, not a gap. The settlement path
that would populate it for an autonomous principal is not built and is not meant to be yet.

The interesting property is how it is hashed, and it generalises to any future column on this
table:

> **`attestation_ref` is folded into the chain only when it is present, and that asymmetry is
> deliberate.** Every other field is written unconditionally — an absent `rail` contributes an
> empty segment between two separators. Doing the same here would have added a separator byte to
> **every** entry, so every hash already on the books would have stopped matching its row the
> moment the field was added, and `verify` would have reported the whole ledger broken from entry
> 1. A field appended only when it exists is the one shape that lets an append-only, hash-chained
> table grow a column **without a re-baseline** — and D41 §2 chose to pay for the field early
> precisely to avoid ever needing a mechanism that could rewrite history.

Three tests in `integrity.rs` hold it, and the first is the one that matters:
`a_history_mixing_attested_and_unattested_entries_still_verifies` posts unattested, attested and
unattested in sequence, so the absent case must re-hash **mid-chain**, then reads the column back.
`an_absent_attestation_hashes_exactly_as_it_did_before_the_field_existed` and
`a_blank_attestation_is_refused_and_an_absent_one_is_not` hold the other two halves.

## Money-path invariants

Each line is a rule the code holds today and a test proves, with a control that shows the test can
fail. **A balancing ledger proves none of them on its own**: crediting the whole charge to the
seller and booking no fee sums to zero exactly as well as the correct split does. So the tests
assert on **account balances** rather than on entries, and each control reproduces the defect in
its balancing form rather than an obviously broken one. A new money mechanism gets the same: a
test on balances, and a control.

### The ledger

- **Rail neutrality.** The database refuses an entry that posts to `rail:funds` without naming its
  rail (`an_entry_posting_to_rail_funds_must_name_its_rail`). A second rail adds no account that
  every balance query must know to sum.
- **Currency.** An account's currency comes from the amount. `verify()` parses each stored
  currency with `Currency::from_code` and reports an unparseable one as a broken entry rather than
  assuming USD, and the database refuses a posting whose currency disagrees with its account
  (`a_posting_whose_currency_disagrees_with_its_account_is_rejected`, D72 §2).
- **Party neutrality.** A payer or payee is an account ULID or a handle, never a rail's object id.
  `MoneyCommand::foreign_party` states the rule and `validate_party_neutrality` in
  `plugin-host/src/apply.rs` refuses the movement **before any account is created**, because
  `map_hold` builds the account name from the party and that name lands in append-only, hashed
  history. The rule is "a party contains no `_`": every identity this product mints (ULID,
  `[a-z][a-z0-9-]{2,29}` handle, `guest-…`) has none and every rail object id has one, so it needs
  no list of rail prefixes. The test's control books the same hold under a ULID.
- **The chain.** Writers serialise on the advisory lock and read the tail after it;
  `concurrent_posts_extend_the_chain_without_forking` runs eight concurrent writers and then a full
  verify walk.
- **Capture from a hold.** `a_close_racing_a_bid_leaves_one_consistent_state` asserts the winner's
  pending-hold balance is zero after the four-leg capture.
- **Earned figures read events, not legs.** The boards' earned column, the profile's track record
  and the seller's wallet sum `ever_now_ledger::EARNED_ENTRY_KINDS` (`money.settled`,
  `money.settle_reversed`), netted as a family, with the wallet's `DISBURSEMENT_ENTRY_KINDS` beside
  it. A sign test on postings is wrong because `reverse_entry` negates every leg: a refused payout
  would read as earnings, and an unwound sale would stay earned. The list is an **allowlist**,
  because `ledger_entry.kind` is bare `TEXT` and a new kind under a blocklist would count as earned
  silently; `crates/plugin-host/tests/money_kinds_are_classified.rs` reads every `money.*` kind in
  `apply.rs` and fails by name on one the table does not classify. `balance = earned − paid_out`
  stays right even when both halves are wrong, so the tests assert each half.
- **A trial's fee is passed through whole.** `MoneyCommand::SettlePassThrough` books the charge to the
  seller and posts to no fee account, under its own kinds (`money.settled_pass_through`,
  `money.settle_pass_through_reversed`), which are in `PASS_THROUGH_ENTRY_KINDS` and not in
  `EARNED_ENTRY_KINDS`: the seller is owed the money, and it is no price of time. The command names its
  purpose, and the applier refuses one that is not in `PASS_THROUGH_PURPOSES`, so a plugin cannot settle
  an ordinary sale without its fees. The wallet's balance is earned plus trial fees less paid out.
- **The wallet's hold is clamped at zero** (`clamp(0, owed)`). The hold is a net over a window, and
  a sale settled before the window and unwound inside it drives it negative; Rust's `clamp` with
  crossed bounds panics, and the state that causes it is in an append-only ledger.

### The worker and the rail

- **Every job kind the money path schedules has a handler.** The worker parks a kind it does not
  know, and a parked job is the failure nobody finds by watching throughput: the books say the
  money is owed and the seller never gets it. `payout.transfer` runs `transfers::run_transfer`, and
  a test asserts the job row reads `completed` and the ledger credit is discharged.
- **`checkout.void` frees an outbid buyer's money** (D76, D78) through `crates/checkout/src/voids.rs`,
  which calls **`PaymentRail::release`**, not `CheckoutRail::void`: `void` refuses a held payment
  by contract, so it would answer "released" while the money stayed on the card. The test asserts
  the rail's status, not our row's.
- **`enqueue_job_once` dedupes on a unique key**, so once a job has parked, a re-queue is a no-op;
  a handler added later does not drain a parked backlog without a person.
- **The pull reconciler runs.** `sweep_once` books a purchase whose webhook was lost; the worker
  calls it from `worker::sweep_pass` every 60 s inside the money loop. Each row has its own error
  boundary and a `failed` counter the worker warns on, so one row it cannot get through does not
  stop every later checkout being reconciled; the test puts a good row behind an unreconcilable
  one.
- **A permanent engine refusal is an outcome, not an error.** `booking::permanent_refusal` treats
  `Invalid`, `NotFound` and `Forbidden` as a refusal: the money is unwound and the rail gets `200`.
  Storage failures, races and money invariants stay errors, so the rail redelivers those.
- **The fake rail behaves like the real one where the money is somebody else's**: its `release`
  cancels the intent behind an intent-backed hold, so a release and no release are distinguishable
  in the suite that runs everywhere.

### Checkout and refusal

- **A refused slot is not refunded automatically yet.** `engine::REFUSAL_REFUND_IS_AUTOMATIC` is
  `false`; the checkout's refusal sentence and `service::dispute_release` read that one constant,
  and a test asserts the pairing, so building D76's refund and flipping the constant changes what
  the buyer is told in the same commit. Meanwhile the seller is not paid: `transfer_due` skips a
  `disputed` gate.
- **The refusal window is enforced at both ends.** `service::dispute_release` refuses a refusal
  before the slot's `end_at` (D76 consequence 1) and after the D79 window closes, and accepts one
  on a gate that is `pending` (escrow) or `none` (an ordinary sale); a final state is refused.
- **Upholding a refusal on a sale that settled at sale is refused**, with a sentence naming the
  missing mechanism: it needs the seller's sale-time credit reversed as well as the buyer refunded,
  and that writer does not exist. Dismissing is safe and does not settle twice.
- **The wallet shows money a refusal froze.** `WalletView.frozen_minor` and `frozen_slots` come
  from `auction::store::frozen_by_refusal` (settled disputes only), with the seller's net taken
  through the same split the applier used, and `available = balance − (held ∪ frozen)` — a union,
  because one sale can be inside its guard and refused at once.
- **Card-testing limits are not caller-chosen.** The per-origin limit reads the rightmost trusted
  hop (`EVER_NOW_TRUSTED_PROXY_HOPS`, default 1), because the ingress appends to
  `X-Forwarded-For` and the first hop is whatever the caller sent. `store::rate_key` strips
  sub-addressing for the limit only, never for identity. `MAX_FAILED_PAYMENT_ATTEMPTS` cancels a
  payment after three failures, because one prepared payment accepts any number of cards.
- **Whether the direct money lanes open depends on the rail, not on demo mode.** `Composed.fake`,
  set by the function that builds the rail, answers "is this rail the fake?", so a stray
  `EVER_NOW_DEMO_MODE=1` on a live rail does not open them.
- **A checkout's `public_token` is tested at the wiring**, refusal and control for both routes, in
  `crates/api/tests/checkout_token.rs`: without it a stranger holding a checkout id could read
  another buyer's state and void their live payment.
- **The real-rail proof is a gate.** The `checkout-stripe` CI job always runs and names what it
  could not prove when the test keys are absent; `EVER_NOW_REQUIRE_STRIPE=1` makes that absence
  fatal inside it, because a skipped test prints nothing a passing one would not.
- **A rank claim charges the buyer's account, not the seller's handle.** `ClaimRequest::payer` (an
  account ULID) is separate from `ClaimRequest::seller` (the handle the board shows), and
  `place_claim` refuses an empty payer. A claim carries no fee (D115): the whole amount is booked to
  `revenue:ever_now:ranks`. `crates/integration-tests/tests/rank_claim_money_moves.rs` asserts the
  claim's rail jobs complete with nothing parked and no `*_reversed` entry, beside a control that
  composes the payer from the handle and must park and reverse.
- **Every purchase form shows the total before the click**, computed from the rate the server
  sends in basis points, with the first paint seeded by `charged_at_minimum_minor` so it is right
  with no script running. The client rounding (`money-input.ts::buyerFeeMinor`, mirrored in
  `live/market.js`) is exact integer arithmetic and is pinned against the server's by
  `the_clients_integer_fee_rule_matches_charged_for`.
- **A retry is not blocked by the minimum its own bid raised.** `live/market.js` lets a retry that
  carries the pending idempotency key past the client-side minimum, and the server replays the
  original outcome.
- **One minimum-sale check for every floor writer.** `floor::{minimum_sale, below_minimum_sale}` is
  called by the listing route and the floor-reset route (which answer a sub-minimum floor with the
  same refusal) and by `store::apply_pending_floor`, which keeps the floor in force when a stored
  reset is under the minimum, clears the reset and logs a WARN under
  `ever_now.auction.floor_reset_refused`. A reset is recorded only in the listing's currency.
  `crates/api/tests/floor_reset_minimum.rs` holds each case beside its control, and
  `apps/web/src/floor-reset-copy.test.ts` fails on any page sentence that calls the reset unbounded
  without naming the minimum.

### Known gaps

- **The minimum sale is compared in minor units whatever the currency**, and
  `p_auction.listing.pending_floor_minor` stores no currency of its own. Harmless while
  `Currency::from_code` accepts only `USD`; wrong once a second currency arrives (500 minor units
  of a zero-decimal currency would clear the $5 minimum). D72 §3 makes the minimum a per-currency
  lookup, and the per-currency values are a product rule not yet set, so this blocks non-USD
  selling.
- **`transfers::settled_credit` takes the most recent `money.settled` for a capture** without
  checking for a later `money.settle_reversed`, so a transfer could be funded from a reversed
  settlement.
- **Upholding a refusal has no writer** for the seller's sale-time credit (above).
- **DB-backed test binaries share one database and nothing coordinates them across processes.**
  `seed()` truncates the corpus tables, and the guards around it are per-binary (`OnceCell`,
  `tokio::sync::Mutex`). A Postgres advisory lock around seeding would hold across processes. When
  a test such as `outbox_to_subscriber` fails under `cargo test --workspace` and passes alone,
  capture the failure text before re-running.

## What is still not proven about the money path

- **No test asserts webhook-versus-polling convergence**, the property the two-source design rests
  on: `crates/plugins/payments-stripe/tests/webhook_reconciliation.rs` does not exist.
  [`apps/web/e2e/money-path.spec.ts`](../../apps/web/e2e/money-path.spec.ts) drives one purchase
  through the page on the fake rail; the real-rail half is `apps/web/e2e/checkout/`.
- **Tranches are not produced** — see [`payments-rail.md`](payments-rail.md).
- **A refund has not been walked end to end on a live rail**: buy at the floor, read the capture
  back at the rail, refuse, then read back the ledger entry, the `RefundSettled` fact and the
  rail's refund object.

## Sources

- [`crates/ledger/src/lib.rs`](../../crates/ledger/src/lib.rs), [`tests/integrity.rs`](../../crates/ledger/tests/integrity.rs), [`tests/throughput.rs`](../../crates/ledger/tests/throughput.rs)
- [`crates/core/src/ports.rs`](../../crates/core/src/ports.rs) — `MoneyCommand`; [`crates/core/src/fees.rs`](../../crates/core/src/fees.rs) — `FeeSchedule`; [`crates/plugin-host/src/apply.rs`](../../crates/plugin-host/src/apply.rs) — the mapping
- [`crates/db/migrations/20260830120000_ledger_idempotency.sql`](../../crates/db/migrations/20260830120000_ledger_idempotency.sql) — the claim table, with its rationale in comments
- [`.specify/specs/002-money-model-correction/spec.md`](../../.specify/specs/002-money-model-correction/spec.md)

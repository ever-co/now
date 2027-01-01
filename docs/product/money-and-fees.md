# Money and fees

## Fees (D115)

Both fees are marginal by calendar month (UTC), like tax brackets:

| | First $1,000 in the month (**Starter**) | Above $1,000 (**Pro**) |
|---|---|---|
| Buyer, on top of the price | 5% | 3% |
| Seller, out of the price | 10% | 5% |

A sale of `B` between two parties new this month: the buyer pays `1.05 · B`, the seller receives
`0.90 · B`, Ever Now's gross take is `0.15 · B`. Past both thresholds it is `1.03 · B`, `0.95 · B`
and `0.08 · B`.

- **One rounding per fee, up** (D72 §2.6, FR-002): `ceil((starter_part · starter_bps + pro_part ·
  pro_bps) / 10_000)`. `ever_now_core::FeeBand::fee` is the definition; `apps/web/src/money-input.ts`
  and `apps/web/src/live/market.js` are parity-tested against its table.
- **Buyer volume** is the price of time won this month, refunds and failed captures removed
  (`auction::store::buyer_volume_since`); rank claims and activation never count; a signed-out
  checkout always mints a new account and starts at zero. The fee is **quoted once at prepare and
  frozen** on the checkout (`fee_minor`, `fee_basis_minor`, `fee_month`); booking passes it to the
  engine (`BidRequest::buyer_fee`), which never re-prices it, and settlement accepts any fee
  between the all-Pro and the all-Starter figure.
- **Seller volume** is the price of the seller's settled sales this month, **counted** (FR-041:
  sales to the seller's own linked accounts do not count), reversals netted. The seller fee is
  **fixed at each settlement** by the settlement's month, read from the ledger under the chain
  lock (`ledger::lock_tail`, `plugin_host::seller_month_volume`).
- **Pro badge:** last calendar month's counted sales over $1,000 (exactly $1,000 is not Pro),
  `pro` on every board row and on the profile, as of a closed board's own day.
- **Configuration rows:** the `fee_schedule` table (side, currency, effective_from, threshold,
  rates, ruling) is read at boot into the host's `MoneyScope` (D32 consequence 1, D115).
  `GET /v1/fees` publishes it; `GET /v1/my/fees` gives an account its month.
- Gateway, payout and refund costs are **absorbed inside Ever Now's share and never itemised** to
  either side (D6). An instant payout is free to the seller at every tier: Ever Now absorbs the
  processor's charge, and the rate is configuration (D91 (c)). A payout frequency faster than the
  default batch is elective and carries its own disclosed fee (D55).
- **A rank claim carries no fee (D115).** A $5 rank costs $5 and a climb costs what it adds:
  `place_claim` and `quote_claim` charge the amount entered, and the claim settles as a platform
  charge to `revenue:ever_now:ranks` (D93's shape) with no fee legs. Older claims on
  `seller:platform:ranks` keep the fee postings they were booked with; the ledger is immutable
  (FR-013).

## No stored value (D2)

Ever Now holds no balance for anyone. The seller "Wallet" is a view of the seller's own connected
account at the payment processor (earn and withdraw only), and buyers pay for each purchase by card;
there is no top-up balance. A spendable balance that Ever Now held would be stored value, which is
regulated. Capture-lane funds are not stored value: they are a buyer's prepayment for one specific
slot, held by the processor on a fixed disbursement schedule (D1, D2).

## Payment lanes and disbursement (D1)

- **Hold lane (blocks up to a day):** the leader holds an uncaptured card authorisation; being
  outbid cancels it at once, free; at close the winner's authorisation is captured. The seller's
  transfer follows the close of the refusal window plus the tier's guard (D92). Blocks shorter than
  an hour use the hold lane.
- **Capture lane (week, month):** the leader's bid is captured in full, because a card authorisation
  expires before such an auction ends, so the displayed high bid is always settled money. Being
  outbid triggers an immediate full refund, with Ever Now absorbing the processor's non-returnable
  cost. A week is paid out after the week ends; a month is paid out in weekly parts. There is no
  year block (D15).
- **Hours used over weeks (D123, spec 039):** the buyer pays for the whole pool at the sale and nothing is
  credited to the seller then. Each accepted usage report settles the minutes of its day, and that part is sent 24
  hours later plus the tier's guard. The parts add up to the payment to the cent, and the seller's fee is worked out
  per part from their month. Minutes unused at the expiry are settled to the seller. While a problem is open,
  nothing more is settled or sent.
- **The 30-day money-back (D123):** the unused minutes of a buyer's first pool purchase from a seller, or from the
  seller's workspace, go back with the same share of the buyer fee. Worked minutes are never refunded by it. The
  request waits for the last usage reports, 60 minutes at most (`EVER_NOW_REFUND_REPORT_WAIT`).
- ⚖️ **Open (D112, open point 1):** D1's weekly parts of a month block and D89's rule against
  partial refunds do not fit together when a seller fails part way. No ruling decides which gives
  way, so this doc does not pick.

## Payout trust ladder (D3, D91, D92)

| Tier | Requirement | Payout timing |
|---|---|---|
| 0 — New seller | The processor's onboarding checks (mandatory before any payout) | Refusal window close + 48–72 h guard |
| 1 — ID verified | + an identity check — **optional, and paid for by the seller who asks** (D91 (a), D102) | Refusal window close + up to 24 h guard |
| 2 — Proven | + 5 clean settled sales, no disputes, a 30-day-old account (D91 (b)) | Refusal window close, no guard |

- **The identity check is not built.** It is specified in
  [`specs/026-identity-verification/`](../../specs/026-identity-verification/spec.md); its panel is
  behind `EVER_NOW_IDENTITY_VERIFICATION=1` (default off) with no API route yet, and the badge
  renders only in the seller's own preview. `/pricing`, `/sell` and the dashboard ladder describe
  it in the future tense. No per-verification price is set: `EVER_NOW_IDENTITY_PRICE_MINOR` ships
  unset until the processor's current price is confirmed.
- **Every tier is timed from the close of the refusal window (D92)**, so no money leaves for a
  seller before the buyer's right to refuse has ended, at any tier and for every block size.
  Payout and refund copy says window close plus guard, never slot end plus guard: the two differ by
  up to 24 hours. Whether every sale has a refusal window, or only a sale that is paid after work,
  is open (D112, open point 2).
- The guard attaches to the **settlement batch**, never to each short slot (D3), so tier 2 is
  available at every block size.
- **Payout frequency is a seller preference, never enforced** (D55): batched is the default and
  free; more frequent is elective with its own disclosed fee, shown at the point of choosing.
  KYC gates the payout, identity proof gates a claim — two gates, two moments (D60 §1).
- Seller geography is **limited to the gateway's self-serve payout regions**, enforced at claim
  time, not discovered at first withdrawal (D72 §2.3).

## Settlement and acceptance (D25)

Bidding closes before the slot starts, leaving a settlement window for capture, notification and
contact exchange; D98 §1 sets its length. Instant acceptance is the default; Screened mode, in which
the seller reviews a sale first, is publicly badged, defined and not built. **Silence accepts**; a
refusal has a consequence; there is no second winner. *Pause is for absence, refusal is for
objection, refusal costs something.*

## Payment rails (D30) and no cryptocurrency (D47)

One `PaymentRail` plugin trait with no Stripe concept in its vocabulary; the first implementation is
Stripe Connect with separate charges and transfers, and every other rail is another plugin behind
the same trait with no rewrite of the domain (D30, D47 §3). **There is no cryptocurrency in the
product** (D47). Letting each profile choose its own rail is an intended later shape and is not
built (D47 §4).

## Paid after work (D40)

"Paid after work" holds the seller's money until the slot is over. It protects against
**non-delivery only** — the question is always *"Did `{handle}` give you the time you bought?"*,
never *"Are you satisfied?"*. Silence accepts and releases the money; a refusal costs the buyer
nothing and is counted (D78); the hold and the payout guard are one timeline, not two waits added
together (D92); the seller chooses it, and it is shown on the profile and on every purchase surface.

## Merchant of record (D66)

The merchant of record is a configured value, recorded on every money row.

## Currency (D72 §2.4)

**Settlement is USD-only; the schema is multi-currency from the first migration.** Every stored
money value carries its currency — Postgres, ledger, API payloads, events, receipts; a bare
minor-unit integer with no currency beside it is a defect. An account has a currency and a
mismatched posting is rejected, never converted; the $5 minimum is a per-currency lookup; no
implicit conversion anywhere — a rate, if ever needed, is an explicit recorded step.

## Chargebacks and disputes (D72 §2.2)

An **unrecoverable chargeback is Ever Now's loss**, priced into the take — the alternative is a
debt-collection business against its own sellers. Cheapest prevention: the `EVER NOW` statement
descriptor (D66). Upheld disputes are manual support work in the admin app (D26), funded by
clawback from the seller's gateway balance; clawback authority and strike thresholds are not yet
set in the Terms. Buyer cancellation: free before the slot starts, none after (D74 §2.10).

## Sources

- Money-path invariants: [ledger-and-money-path.md](../architecture/ledger-and-money-path.md#money-path-invariants)

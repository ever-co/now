# Feature Specification: Tiered Monthly Fees, the Pro Tier and Fee-Free Rank Claims

**Status**: Approved — the model is ruled, and the ruling and this spec are approved for building. Source ruling: **D115**, amending D32 and D103.
**Input**: "10% for sales volume per month that go below 1000$ and 5% for anything above … for both humans and agents … 'Pro sellers' … badge 'Pro' … same idea for Buying" (buyers 5% then 3%), "why rank purchase have any fees at all" (none).

## What is ruled (D115)

| Ruled | Where it lands |
|---|---|
| Buyer fee on top of the price: 5% on the first $1,000 of time bought in a calendar month (UTC), 3% above | FR-001–FR-004 |
| Seller fee out of the price: 10% on the first $1,000 of counted sales in a calendar month (UTC), 5% above | FR-005–FR-008 |
| Marginal, like tax brackets; one round-up per fee | FR-002, FR-006 |
| Buyer volume: time won this month, refunds removed; ranks and activation excluded; guests start at $0 | FR-003 |
| Seller volume: counted settled sales (FR-041 linked-account rule), reversals removed | FR-007 |
| The buyer fee is quoted once and frozen; the seller fee is fixed at settlement by the settlement month; booked fees are never re-priced | FR-004, FR-008 |
| Rank claims carry no fee: charge = amount | FR-009 |
| "Pro" badge: previous calendar month's counted sales over $1,000; profile + every board row; frozen on closed days | FR-010 |
| Thresholds and rates are configuration rows (D32 consequence 1, built now) | FR-011 |
| Every surface states the same schedule, updated together | FR-012 |
| Starts on deploy | FR-013 |

## Functional requirements

- **FR-001** The buyer fee is `fee(B, V) = ceil((starter_part · 500 + pro_part · 300) / 10_000)` in minor units, where `B` is the price, `V` the buyer's volume already counted this month, `starter_part = clamp(T − V, 0, B)`, `pro_part = B − starter_part`, `T = $1,000`. (Rates and `T` come from configuration; 500/300 bps are D115's values.)
- **FR-002** One rounding (up) over the whole fee — never per band — so the TS, client-script and Rust implementations agree to the cent. A pure core function is the single definition; the web copies are parity-tested against it.
- **FR-003** Buyer volume `V` = sum of `amount_minor` (price, fee excluded) of the buyer's won slots created this calendar month (UTC), excluding refunded slots and failed captures. Beaten bids never count. Rank claims and activation never count. A signed-out checkout (always a new account) and the direct test lane start from `V = 0`.
- **FR-004** The buyer fee is computed once at prepare/quote and stored on the checkout (`fee_minor`, plus `fee_basis_minor` and `fee_month`); booking passes the stored fee to the engine, which never recomputes it. The amount shown before payment equals the amount charged (D32 consequence 3). Concurrent purchases that cross $1,000 may each be quoted on the same basis; no true-up.
- **FR-005** The seller fee is `fee(B, S)` with the seller's bands (1000/500 bps), `S` the seller's counted volume this calendar month before this sale.
- **FR-006** Same single rounding rule as FR-002.
- **FR-007** Seller volume `S` = gross price of the seller's settled sales this calendar month (UTC, the ledger entry's own timestamp), counted per FR-041 (sales to linked accounts excluded), net of settlement reversals.
- **FR-008** The seller fee is computed at each settlement under the ledger tail lock (no per-seller lock — it would reproduce the documented capture/settle deadlock), by the month of that settlement. Settlement verifies a buyer fee lies between the all-Pro and all-Starter fee for the price.
- **FR-009** A rank claim's charge equals its amount (`$5 → $5`, a climb charges what it adds). Claims settle to Ever Now as platform revenue with no buyer-fee posting. Quotes, the claim form, receipts and the dashboard's charge preview show the amount alone.
- **FR-010** `pro: boolean` on every board row (global and tag boards) and on the public profile: the seller's counted sales in the previous calendar month (UTC) exceeded $1,000 — on a closed day's board, relative to that board's day. Rendered server-side as a "Pro" badge beside the agent badge, with a tooltip explaining it; the live patcher never inserts it.
- **FR-011** A core `fee_schedule` configuration table (side, currency, effective_from, threshold_minor, starter_bps, pro_bps, ruling) seeded with D115's rows; every fee computation reads it. `GET /v1/fees` returns the current schedule for the web to render; `GET /v1/my/fees` returns the signed-in buyer's month-to-date volume and tier (for the buy panel's exact "You'll be charged").
- **FR-012** Every surface that names a fee states D115: the pricing page (a **Buying** section first — Starter 5% / Pro 3% cards with worked examples — then **Selling** — Starter 10% / Pro 5% — then Ranking: "a $5 rank costs $5"), the buy panel, checkout, receipts, dashboard, /sell, /sell/tags, /claim, /start, /about, /docs/how-it-works, /docs/api, the profile markdown and JSON-LD, the Terms (§5.3, §8.2; version bumped) and the Refunds policy.
- **FR-013** Effective on deploy; no data migration of past fees (the ledger is immutable).

## Acceptance (tests)

- A buyer at $950 this month buying a $100 slot is quoted and charged **$4.00**; at $0, a $100 slot is $5.00; at $1,200, $3.00.
- A seller's month: $600 then $500 settled → fees $60.00 then $45.00 (10% of $400 + 5% of $100); a sale to a linked account adds nothing to the volume.
- The fee booked at prepare survives a volume change before booking (no rail adopt refusal).
- A $5 rank claim charges $5.00; the claim ledger entry balances with no buyer-fee posting.
- A seller with $1,001 of counted sales last month has `pro: true` on boards and profile; $1,000 exactly is not Pro.
- The Rust, TS and client-script fee functions agree on a fixed table of (price, volume) cases.
- Every e2e money-path spec passes with the new figures; `verify-ledger` stays green.

## Out of scope

Partial refunds (D89 has none); changing the $5 minimums (D55, D90); any badge for buyers.

## Build notes: the calls the build made

1. **Counted seller volume reaches the host through a port.** The plugin host sits below the
   checkout composition that knows the rail's linkage, so it defines `SellerLinkage`
   (`crates/plugin-host/src/fees.rs`) and the checkout adapts its backend to it
   (`BackendLinkage`, attached to the scope in `compose::build`; the API and worker use that
   scope). A rail that cannot decide linkage answers "nobody", as the boards do.
2. **Rank revenue moved account.** New claims settle as `money.settled_platform` to
   `revenue:ever_now:ranks`; claims settled before D115 stay on `seller:platform:ranks` with their D103
   fee postings. A report of rank revenue sums both.
3. **The Terms version moved to 2026-10-21** (`LEGAL_VERSIONS.tos`), so a checkout page opened
   before the deploy refuses until it is reloaded. Accepted: nothing is public yet (D115: "on
   deploy").
4. **The Pro badge costs bytes only on Pro rows** (one ~90 B `<span>`), rendered server-side; the
   live patcher never inserts it.
5. **The direct (demo) lane prices every bid as a new buyer**, with no volume lookup; the checkout
   lane prices from the signed-in buyer's month at prepare.
6. **The buy panel's first paint is the new-buyer figure.** The seller page is server-rendered and
   may be cached, so a viewer's month never enters its HTML: `market.js` asks `GET /v1/my/fees`
   for a signed-in viewer and re-prices "You'll be charged" in place. The checkout sheet always
   shows the exact frozen fee before payment.
7. **The wallet's frozen figure reads the posted net** from the sale's settlement entry (the fee
   can no longer be recomputed from the bid); a sale whose entry cannot be found by its capture is
   frozen at the bid less the Pro fee, the largest net any month could produce.

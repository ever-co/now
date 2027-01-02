# Implementation Plan: Usage reports, minute pools and settlement per report

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D123**, amending D89 for
pool listings and the D3 / D72 2.5 / D92 transfer clock; D120 names the payee). Feature 034 gives workspaces,
the reserved `usage.write` scope (`crates/auth/src/workspace.rs`), the read-back
`GET /v1/seller-workspace/slots/{id}` (`crates/api/src/seller_workspace/readback.rs`), operator windows and payee
routing; Features 030, 031, 032 and 036 are built. Feature 033 phase A gives `time.slot_won` v2 with `settlement`,
`pool_id`, `pool_minutes`, `expires_at`, `first_purchase` (null until here), the event catalogue
(`crates/plugins/webhooks/src/catalogue.rs`) and `contracts/events/`. What the problem statement says of
`p_auction.slot`, `Settle`, `transfer_due` and the D89 gate holds.

**Approval gate**: passed — every OP default applies (OP-039-1 … OP-039-7). The D89 gate's counted exemption lands
with this feature's phase A, never before (FR-028).

**Order**: after 033 phase A (the v2 fields, the catalogue) and Feature 037 (pools are sold through its fixed-price
purchase, US1; `per_member` reads its member rates); 033 phase B owns `payout.paid` and the refund seller copies
this feature fills (`usage` / `adjustment` lines, `reason: money_back`). This feature lifts Feature 037's `per_member`
refusal on pool listings and unblocks Feature 040's pool trial, Feature 041's usage source (`usage.accepted`), Feature 042's
`offer.settlement`, and Feature 035 Part B (spec 035's plan: "starts after Feature 034 and Feature 039 land").

## Summary

A listing gains `settlement = pool` (workspace accounts only, never escrow). Every sale on it writes a **pool** in
the sale's transaction — price, buyer fee, unit, minutes, frozen member rates, `expires_at`, `first_purchase` —
and settles nothing: the capture stays `payable:{buyer}`. A workspace credential posts daily **usage reports**
(`usage.write`) in versions; each accepted final version draws the pools it names under a row lock and settles one
**slice** per pool with a new core command, `SettleSlice` (cumulative-floor rounding, the closing slice takes the
remainder; seller fee priced per slice by the applier from the seller's month). A correction down is
`ReverseSlice`. Each slice transfers as a D1 tranche 24 h after acceptance plus the tier guard. Expiry settles the
remainder to the seller; a first purchase's undrawn value can be refunded within 30 days (money-back); disputes
freeze slicing. Board hours count drawn minutes, never the validity window.

## Technical Context

**Primary Dependencies**: `crates/core` (`ports.rs` `MoneyCommand` and its exhaustive `rail_op`; `money.rs` — the
pro-rata tranche rounding `split_rate`'s doc asks for), `crates/plugin-host` (`apply.rs` arms beside `map_settle`,
`compensate_terminal_failure` kinds; `fees.rs` `seller_month_volume`), `crates/ledger` (`EARNED_ENTRY_KINDS`) and
its copy in `crates/plugins/wallet/src/store.rs`, `crates/plugin-host/tests/money_kinds_are_classified.rs`,
`crates/plugins/auction` (migration; `engine.rs` `decide_buy_now` / `decide_close` and Feature 037's purchase decision
build the pool and emit no `Settle` and no `payout.transfer` job; `service.rs` `transfer_due`,
`cancel_before_start`, `dispute_release` / `resolve_dispute`; `store.rs` hour reads), `crates/checkout`
(`transfers.rs` slice tranches; `sale_facts` from 033 A), `crates/worker/src/lib.rs` (`pool.expire`, slice
transfers, the money-back decision), `crates/api` (`seller_workspace.rs` report route and its rate limit,
`seller_workspace/readback.rs`, `my.rs`, `slots.rs`, `boards.rs` `stats`, `og.rs`, `openapi.rs`),
`tools/check-feature024-d89.mjs` + `tests/architecture/feature024-d89.test.mjs`, `apps/web` (dashboard purchases
view, `checkout/view.ts`, `routes/dashboard/workspace.tsx`, `routes/tos.tsx`, `routes/refunds.tsx`).

**Storage**: one auction-plugin migration (D70): `p_auction.listing` + `settlement`, `pool_validity_days` (FR-001);
`p_auction.pool` (FR-003); `p_auction.usage_report` (versions, keyed by `(workspace_id, engagement_ref,
profile_handle, billing_day)`, `idempotency_key` unique, the stored body hash and acknowledgement); `p_auction.pool_draw`
(version × pool × minutes); `p_auction.pool_slice` (FR-016). New ledger kinds `money.settled_slice` and
`money.slice_reversed` (`ledger_entry.kind` is TEXT; no ledger migration). Existing listings stay `block`.

**Testing**: real-Postgres money tests with ledger, idempotency and concurrency (constitution VII): A1–A10, FR-023's
invariant asserted at the end of every path, a 100-iteration concurrent-report race on one pool (A10), money-back
racing a report; the fake rail's D1 tranches; Stripe TEST through the `checkout-stripe` CI job for capture →
slices → transfers → money-back (SC-005); the D89 gate's self-test (SC-007); every existing auction and checkout
test unchanged (block sales stay D89's).

**Constraints**: D123 — pool listings only, block and auction sales byte for byte; constitution III — `f` as an
exact rational, `floor` on cumulative totals, the closing slice takes the remainder, the applier (never a plugin)
prices the seller fee per slice from the seller's month (D115), rounded up (D72 2.6); D13 — report version, draws,
slices, ledger entries and `usage.accepted` in one transaction; D86 / D30 — no buyer data and no rail id in a
report or its events; D72 — a pool settles in its sale's currency only; D50 §1 and constitution I — eligibility
reads the account's workspace, handed in by the API, never `kind` or `managed_by`; D89 gate — the exemption names
D123 and is counted, and no field is renamed to dodge a pattern; no real money: fake rail and Stripe TEST only,
and no transfer to a hosted Ever Ops payee before D120's entity exists (D120).

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | Pools, reports and slices in the auction plugin beside the sale; the API hands in the workspace | PASS |
| II. Permissive licences | No new dependency (`rust_decimal` is in the tree) | PASS |
| III. Money path is privileged | Two core commands priced by the applier; cumulative rounding with a remainder test; ledger + idempotency + race tests | PASS |
| IV. Real-time | `usage.accepted` on `seller/{handle}` with an empty public allowlist; boards patch on drawn hours | PASS |
| V. Measured performance | One pool row lock per draw; one slice per pool per version; reports rate-limited (FR-012) | PASS |
| VI. Spec first | Approved, D123 filed | PASS |
| VII. Done = spec + docs + tests | A1–A10 with controls; E2E on Stripe TEST | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — pools, reports, slices** | migration; `SettleSlice` / `ReverseSlice` + rounding rule; pool listing write; pool at sale (no settle, no transfer job); report route, validation, versions, bounds, acknowledgement, rate limit; slices and their transfers; expiry; board hours; `usage.accepted`; `time.slot_won` pool fields; D89 counted exemption; OpenAPI + SDK | FR-001–FR-019, FR-024a, FR-026, FR-028 | A1–A4, A6–A8, A10; SC-001–SC-003, SC-006, SC-007 |
| **B — money-back, cancellation, disputes, read-backs** | `POST /v1/my/purchases/{slot_id}/money-back` and its wait; free cancellation of an untouched pool; pool disputes; refund copies' fields; the pool on the read-backs and on the buyer's own routes (never on `GET /v1/slots/{id}`, which takes no credential) | FR-020–FR-024, FR-025 (data) | A5, A9; SC-004, SC-005 |
| **C — web and policy** | buyer's purchase view; the checkout line; the console's pool setting; Terms and Refunds drafts; product docs | FR-025, FR-027, FR-029 | US7; SSR tests JS off; e2e on the fake rail |

## Assumptions (recorded per "use defaults")

- A **trial pool** (Feature 040) is written with `price_minor = 0` and `buyer_fee_minor = 0` — its fee is the
  pass-through, not a price of minutes — so it draws and caps minutes and produces no slice, no money-back and no
  expiry money; phase A builds that zero-price branch and A6's control uses it.
- `first_purchase` here is FR-006's (no earlier **pool** sale from the workspace) and decides the money-back;
  `time.slot_won.first_purchase` keeps 033's meaning (any earlier sale, `store::bought_before`), and
  `/docs/api` says they answer different questions.
- Hours sold count a pool's drawn minutes as each slice settles, at every read that sums `end_at - start_at` today:
  `store.rs` `seller_hours_by_buyer`, `hours_by_buyer_settled_in`, `seller_stats`, `seller_track`, `boards.rs`
  `stats`, `og.rs` `latest_settled_sale` — not only `seller_stats` (FR-026).
- A pool's slot keeps `end_at = expires_at` until it closes, then moves to the close; its `slot.ended` job is re-due
  at the close and `time.slot_ended` fires once.
- Pool disputes get their own arm: open while the pool is `active`; `dispute_release`'s "after the slot ends"
  window does not apply (a pool's end is its expiry).
- The money-back wait is a job, not a held request: the route answers `202` (decision pending), the job decides at
  request + `EVER_NOW_REFUND_REPORT_WAIT` or at the next accepted report, whichever is first.
- Reports use their own per-workspace bucket (600 a minute) through the existing `writes_in_last_minute` helper.
- `usage-reports?since=` pages like 034's read-back, and inherits its known follow-up (ULID order is not strict
  commit order).
- `team_rate` and `per_member` rates are frozen on the pool at sale from Feature 037's listing and member rates.

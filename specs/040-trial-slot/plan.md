# Implementation Plan: The trial slot — application, seller approval, a $9 fee passed through to the seller

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D124**, amending D115 for the
trial fee; the pool shape rides D123). Feature 034 gives the reserved `trial.decide` scope (`crates/auth/src/workspace.rs`), operator windows with
counted holds (`p_auction.operator_hold`, `crates/plugins/auction/src/operator.rs` `hold` / `book` / `release`),
payee routing and the workspace console; 030 / 031 give kinds, members and badges. Feature 033 phase A gives
`time.slot_won` v2 with `sale_type` with `trial`, `trial_application_id` and
`risk` (null until here); the trial event schemas are 033 phase B. The checkout still knows only `bid`,
`claim`, `activation` (`crates/db/migrations/20260902120000_checkout_intent.sql`); Feature 037 adds `purchase`.

**Approval gate**: passed — every OP default applies (OP-040-1 … OP-040-7).

**Order**: after Feature 039 (a pool listing's trial is its zero-price 240-minute pool, US5.1 / A7) and Feature 037 (both migrate
`checkout_intent.kind` and the auction crate); needs 033 phase B's trial schemas and `payout.paid` `trial_fee` line.
Feeds Feature 042's `offer.trial`, Ever Ops's trial operations, and northwind.example's trial button. It ships either way:
on a block listing a trial is a slot of up to 4 hours.

## Summary

A listing may offer a trial (`trial_offered`, `trial_hours`). A new **`trials` plugin** owns applications and their
state machine — applied → approved → paid → started → ended, with declined, expired and cancelled — one per company
per seller (a partial unique index), decided in the console or through `trial.decide`, with timers for the 14-day
decision and the 48-hour payment window. Approval freezes the fee and holds the operator window. Payment is a new
checkout kind `trial` charging exactly the frozen fee with no buyer fee; booking applies a new core command,
**`SettlePassThrough`** — the whole amount to `seller:{account}`, nothing to any `fees:ever_now:*` or `revenue:ever_now:*`
account — creates the trial sale (a zero-price pool on a pool listing, else a slot of `trial_hours`), and
publishes `time.slot_won` with `sale_type: trial` and `risk`. The fee transfers at the scheduled start plus the tier
guard; a seller's cancellation before the start reverses it exactly.

## Technical Context

**Primary Dependencies**: new `crates/plugins/trials` (migrations, state machine, timers, events); `crates/core`
(`ports.rs` `SettlePassThrough` + its `rail_op` arm), `crates/plugin-host` (`apply.rs` arm and its purpose check,
compensation kinds), `crates/plugin-host/tests/money_kinds_are_classified.rs`; `crates/plugins/auction` (listing
trial fields; the trial sale; `operator.rs` holds; `store.rs` `buyer_volume_since`); `crates/checkout` (`store.rs`
`Kind::Trial`, `prepare.rs` / `booking.rs`, `transfers.rs`); `crates/contracts/payments/src/checkout.rs` and
`crates/plugins/payments-stripe` / `payments-fake` (risk on a paid checkout, beside the `instrument_digest`);
`crates/api` (`plugins.rs`, application routes, `seller_workspace.rs` decision routes, `main.rs` config,
`openapi.rs`); `crates/worker/src/lib.rs` (timers, the fee transfer); `apps/web` (`routes/[handle].tsx`, the form,
`routes/dashboard/index.tsx`, `routes/dashboard/workspace.tsx`, `routes/tos.tsx`, `routes/refunds.tsx`).

**Storage**: trials plugin `p_trials.application` (FR-003) with the partial unique index of FR-006; auction migration:
`listing.trial_offered`, `listing.trial_hours` (FR-001), `slot.trial_application_id` (by value, no cross-schema key — the
marker the volume exclusions read), `operator_hold.holder_kind` gains `trial`; core migration: `checkout_intent.kind` gains
`trial` (after Feature 037's `purchase`). New ledger kind `money.settled_pass_through` and its reversal.

**Testing**: real-Postgres tests A1–A10 with controls; money paths with ledger, idempotency (a replayed booking
posts one entry) and concurrency (A9's 100-iteration approval race; two payments of one application) tests
(constitution VII); the whole flow on the fake rail and on Stripe TEST through the `checkout-stripe` CI job (SC-001).

**Constraints**: D124 — the exemption is the trial fee's alone: the applier accepts `SettlePassThrough` only for
purpose `trial-fee` (A10), and it is not in `EARNED_ENTRY_KINDS`, so seller volume, Pro and counted earnings never
see it (FR-013); D93 — the fee-free precedent, a different command because a seller is paid; D32 — Stripe's cost is
absorbed, never itemised (OP-040-1); D55 — boot refuses a fee below the minimum sale; D66 / D72 — entity and one
currency on the row; D86 — the form says the seller sees the work e-mail; D85 — application text private, bounded,
never public; D50 §1 / D124 — any listing may offer a trial, nothing reads `kind`; D89 — the fee is non-refundable,
unused trial minutes expire, no new D89 exemption (a pool trial uses 039's surfaces); D30 — `risk` carries the
peppered digest, never a rail id; D57 — a seller's linked account cannot trial itself; constitution I — the
plugin disabled ships zero bytes and no routes; VIII — the six `EVER_NOW_TRIAL_*` keys with safe defaults (spec 035's
configuration table lists the fee, cap and validity keys); no real money: fake rail and Stripe TEST only.

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | Applications in a new `trials` plugin; the trial sale in the auction plugin; the API composes | PASS |
| II. Permissive licences | Public-suffix data: the canonical list is MPL-2.0, so the registrable-domain table is written here (Assumptions) | PASS (verify) |
| III. Money path is privileged | One core command, purpose-checked by the applier; exact reverse on cancellation; ledger, idempotency and race tests | PASS |
| IV. Real-time | Trial events in their transactions on the seller's and workspace's topics; none public | PASS |
| V. Measured performance | One index probe per application; one window row lock per approval | PASS |
| VI. Spec first | Approved, D124 filed | PASS |
| VII. Done = spec + docs + tests | A1–A10 with controls; E2E on Stripe TEST | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — applications and decisions** (no money) | `trials` plugin + migrations; listing trial fields; config keys; apply (signed in with the work e-mail, company key, free-mail override, linked-account refusal); one per company per seller; console + `trial.decide` decisions; approval holds the window and freezes the fee; timers; trial events | FR-001–FR-010 | A4, A5, A9; US2.2–2.3 and US3 without payment; SC-003, SC-004 |
| **B — the money path** | `SettlePassThrough`; checkout kind `trial`; booking (sale, hold booked, pass-through, `paid`, `time.slot_won`); volume and Pro exclusions; fee transfer + `payout.paid` `trial_fee`; seller cancellation; risk from the rail | FR-011–FR-018 | A1, A2, A3, A6, A7, A8, A10; SC-001, SC-002, SC-005 |
| **C — web** | "Request a trial" and the form; the applicant's page; the console list and decision; `offer.trial` on the projection; Terms and Refunds trial clause | FR-019–FR-021 | US1.1, US4; SSR tests JS off; e2e on the fake rail |

## Assumptions (recorded per "use defaults")

- **Registrable domain (FR-005)**: no public-suffix crate is in the tree, and the Public Suffix List is MPL-2.0, which
  constitution II and `deny.toml` exclude. The plugin carries its own Apache-2.0 table of multi-label suffixes
  (`co.uk`, `com.au`, …) and the built-in free-mail list, written here — "no permissive equivalent exists" is
  constitution II's stated reason. An unlisted multi-label suffix makes one company per subdomain: the safe side.
- A trial on a pool listing is 039's zero-price pool of `EVER_NOW_TRIAL_MAX_MINUTES`; on a block listing a slot of
  `trial_hours` with `amount_minor` = the fee; either carries `trial_application_id`, which `buyer_volume_since`
  and the earned and Pro reads exclude. Trial hours delivered count in hours sold; the fee counts in no money figure.
- `offer.trial` is projected in Feature 042's shape (`{offered, hours, fee_minor, currency}`), not FR-019's `{offered, hours,
  fee}`, so the two specs meet once.
- 033 FR-017's trial schemas list `kind` as `agent | team`; OP-040-6 lets a person offer a trial, so 033 phase B
  should publish `human | agent | team` (raised there).
- The approval hold is `operator::hold` with `holder_kind = trial`, booked by the payment and released at decline,
  `pay_by` or expiry; an automated profile holds nothing and starts at payment.
- The fee transfer is a `payout.transfer` job due at `scheduled_start` + the tier guard (OP-040-2), to the routed
  payee (034). A cancellation after the transfer reverses it from the seller's next transfer (`adjustment`).
- If Feature 039 is not merged when this is built, pool listings cannot exist: the block path ships and A7 waits for Feature 039.

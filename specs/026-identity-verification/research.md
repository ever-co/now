# Research: Feature 026 — the readings the charge waits on

**Feature**: [spec.md](spec.md) · **Plan**: [plan.md](plan.md)

## 🛑 MUST-CONFIRM — read from Stripe's own pricing page before any charge is coded

Nothing below may be filled in from memory, from D3's "~$1.50", or from any Ever Now document. Each row
needs the URL it was read from and the date. Until every row is filled, `EVER_NOW_IDENTITY_PRICE_MINOR`
stays unset and the feature reports `offered: false`.

| # | Question | Reading | Source URL | Read on | Read by |
|---|---|---|---|---|---|
| 1 | Per-verification price (document check) | *(unfilled)* | | | |
| 2 | Billing unit — per session, per attempt, or per verified result (decides whether a re-submission after `requires_input` costs Ever Now twice) | *(unfilled)* | | | |
| 3 | Matching-selfie option — priced separately? | *(unfilled)* | | | |
| 4 | Identity enabled on each platform entity's Stripe account (D66 — per entity), in test AND live mode | *(unfilled per entity)* | | | |
| 5 | Price variance by document country (if any) | *(unfilled)* | | | |
| 6 | Test-mode simulation path for SC-011 (how a test verification is completed) | *(unfilled)* | | | |

When 1–5 are read, the seller price is set per environment (`EVER_NOW_IDENTITY_PRICE_MINOR` in
the deployment configuration). The margin is `price − reading 1 (× reading 2 factor)`, and
it is a configured number, never derived in code.

## Decided by earlier law (no research needed)

- **What the check is**: Stripe Identity document + matching selfie — D3.
- **What it buys**: tier 1, guard 0–24 h from refusal-window close (D92), an "ID verified" badge — D3.
- **Who pays**: the seller who opts in — D102, amending D91 (a).
- **Rail and seam**: Stripe behind a rail-neutral trait, `async-stripe` rc.8 exact — D30, D66, D67.
- **Plugin and schema ownership**: `crates/plugins/identity`, `p_identity` — D21, D70, D71.
- **No live charge before counsel signs** — D81.
- **Positive-only mark** — spec 018 FR-060 (from D58's connect-to-verify posture).

## Baseline facts

- `p_wallet.seller` has `tier`, `id_verified_at`, `proven_at`; `set_tier` and `guard_hours` exist
  (`crates/plugins/wallet/src/store.rs`); tier 1's guard is 24 h.
- The only tier writer is `POST /v1/staff/accounts/{id}/payout-tier` (`crates/api/src/staff_ops.rs:706`);
  `GET /v1/my/payouts` hard-codes `"tier": 0` (`crates/api/src/payouts.rs:83`).
- `checkout_intent.kind` is `CHECK (kind IN ('bid','claim','activation'))`
  (`crates/db/migrations/20260902120000_checkout_intent.sql`); the Activation SKU is the fixed-price,
  fee-free, `SettlePlatform` model (`crates/plugins/activation/src/lib.rs`, `crates/checkout/src/quote.rs:157`).
- The Stripe webhook router has no `identity.*` arm (`crates/plugins/payments-stripe/src/webhook.rs:route`).
- Neither the profile card nor the board row reads `id_verified_at`; no public JSON carries it.
- `apps/web/src/app.css` is a lane-collision file and is at the 32,768 B inline ceiling — badge CSS goes
  in `routes/profile.css` and the board's page sheet.
- The three public surfaces that promised the badge (`/pricing`, `/sell`, the dashboard ladder) were
  re-tensed in this package's PR.

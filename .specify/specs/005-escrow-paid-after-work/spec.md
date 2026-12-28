# Feature Specification: Escrow — "paid after work"

**Status**: Built. D40 pulled this immediately after the MVP money path.
Where this spec makes an engineering default beyond the rulings, it says so inline.

**Input**: Rulings **D40** (escrow pulled forward; the line that must not be crossed), **D25**
(settlement and acceptance; silence accepts; refusal costs something), **D35** (no quality
warranty), **D16** (no deliverable defined), **D3** (payout ladder — reconciled, not stacked).

---

## What this is

A seller-selectable mode — **displayed on the profile and every purchase surface** (D40.4) — in
which the winning buyer's money is **captured at the sale but allocated to the seller only after
the slot happened**. It protects against **non-delivery and nothing else**:

> **The release question is literally _"Did `{handle}` give you the time you bought?"_ and never
> "Are you satisfied?"** (D40). The gate is *did this happen*, not *was this good* — anything else
> silently repeals D35 and makes Ever Now the arbiter of work it never saw.

## The mechanism

The ledger already speaks every word this feature needs; escrow is **deferring the existing
`Settle`**, never a new money primitive.

| Moment | Escrow OFF (default) | Escrow ON |
|---|---|---|
| Auction close / buy-now | `Capture` + `Settle` | `Capture` only; slot enters `release_state = pending`; an `escrow.release` job is scheduled at `slot.end + window` |
| Buyer confirms ("yes, I got the time") | — | `Settle` now (early release) |
| **Silence** through the window | — | **The job releases: `Settle`** — silence accepts (D40.1); escrow must not become withholding by inattention |
| Buyer refuses within the window | — | `release_state = disputed`; **no money moves**; the refusal is recorded against the buyer (a refusal is an objection with a consequence, D40.2) |
| Resolution (admin, D14's surface) | — | Upheld → `Refund` (capture, full); dismissed → `Settle`. Either way the dispute record survives |

- **The window** scales with the slot (D25's settlement-window scaling, applied here as the
  release window — engineering default pending exact ruled values): 2 h past slot end for blocks
  under a day; 24 h for a day and longer. Configuration, never literals.
- **D3 reconciliation (D40.3)**: when escrow is on, payout eligibility runs from the release
  moment and the trust-ladder guard on the same transaction is waived — the two never stack. (The
  payout scheduler itself is not yet built; this rule is recorded here and in the payouts work.)
- **What "refusal costs" (engineering default, flagged)**: the refusal is stored, counted, and
  surfaced to resolution; a buyer's dispute record travels with them. Any monetary cost of
  refusal needs a ruling and is NOT implemented.
- **The wording is server-authored.** The release question string ships from the API on the slot
  payload, so no surface can drift to "are you satisfied?". A test pins the exact wording.

## Acceptance scenarios

1. **Given** an escrow seller, **when** their auction settles, **then** the effects carry the
   `Capture` and **no `Settle`**, the buyer sees the slot commitment as always (D36), and the
   seller's owed balance is **zero** until release. *Control: the same close without escrow must
   carry the `Settle` — the existing close tests are that control.*
2. **Given** a pending release, **when** the buyer confirms, **then** the seller is owed their net
   in the same transaction, and the release job later finds nothing to do.
3. **Given** a pending release and a silent buyer, **when** the window elapses, **then** the
   worker releases — the ledger shows the normal D32 split, dated at release.
4. **Given** a pending release, **when** the buyer refuses, **then** NO money moves, the state is
   `disputed`, and the release job later finds nothing to release (a dispute freezes silence).
5. **Given** a dispute upheld, **then** the buyer is refunded **in full** (charge including buyer
   fee — Ever Now absorbs its fee on a non-delivery, because keeping a fee on time never given is
   revenue from nothing); **given** it is dismissed, **then** the seller is settled normally.
6. **Idempotency**: every transition rides the ledger's idempotency claim (`slot_id`-derived
   keys); a replayed confirm/release/resolve moves nothing twice.

## Out of scope

- Screened acceptance mode (D25.2) — separate feature; still open whether it ships at MVP.
- Any monetary cost of buyer refusal (needs a ruling).
- The payout scheduler (D3) — only the non-stacking rule is recorded here.

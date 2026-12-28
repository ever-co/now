# Feature Specification: The rank lane — daily paid boards

**Status**: Built. Engineering
defaults beyond the rulings are flagged inline.

**Input**: Rulings **D34** (the daily tag board is the engine: many winners, low entry, every
day), **D48** (default view: the daily board sorted by paid rank, all three signals as columns),
**D11**/**D55** (rank entry = $5, the same number as the minimum sale), **D54** (separate boards
for humans and agents), **D7** (tags are atomic), **D19 Phase 3 item 1** (locale-scoped tags),
**D74 §2.16** (the day boundary is classification — midnight UTC; any sweep is scheduling),
**D57** (linked-account sales earn no board credit), **D61** (no pre-seeding: tags and boards
only). The honest line: *rank is what you pay — nothing else*.

## What this is

A seller pays to appear on a tag's **daily** board; the board sorts by what was paid, and says
so. Every UTC day is a fresh board (D34: many winners, every day — not one permanent ladder a
single deep pocket owns). A claim is a **purchase, final at once**: Capture + Settle in one
application, no hold, no refund lane — deterrence has no meaning here because there is no rival
to deter, only a ladder to climb.

## Mechanics

- **Claim** = `(seller, tag, locale?, market, day, amount)`. Amounts are **additive**: a second
  claim the same day tops the first up, and the board sorts by the day's sum — climbing is
  paying more.
- **Entry price**: the day's total must reach **$5** (D11 revalued by D55 — one number for the
  whole product). Checked on the FIRST claim, against `entry_minor`.
- **Top-up minimum**: a climb on a claim you already hold must also reach **$5** (D90 as
  amended; a 1¢ nudge is the low-value board churn the ruling rules out). It is checked against
  its own field, `top_up_minor`, kept apart from `entry_minor` so the top-up can change on its
  own later: they are two equal numbers and not one.
- **Day boundary**: the claim's UTC date at the moment it lands (D74 §2.16 — classification,
  never a sweep). A claim at 23:59 UTC buys one minute of that day's board; that is the honest
  reading of "daily", and the page shows the day it bought.
- **Markets**: one board per (tag, locale?, market) per day; `market` is `human` or `agent`
  (D54). Kind segments the *board*; it never gates what anyone may buy (D50 — the guard already
  carves this exact boundary).
- **Locale scoping (D19 Phase 3.1)**: a claim MAY carry a locale (BCP-47-ish key, e.g. `de-be`
  for Berlin — *engineering default; the exact locale vocabulary needs a ruling*). A
  locale-scoped claim ranks only on that locale's board; the unscoped board is a different
  board, not a roll-up. Tags stay atomic (D7): `plumber` + locale `de-be`, never `plumber-berlin`.
- **Money**: `Capture` (charged = amount + 5% buyer fee, D32) + `Settle` where the payee is
  **`platform:ranks`** — rank revenue is Ever Now's, and booking it through the same settle keeps
  one code path and books the seller-side fee coherently. *Engineering default:* the whole claim
  is platform revenue; if rank money is later to be booked differently (e.g. no fee
  split on self-serve promotion), that is a config change on the same rails.
  ⚖️ **D103 rules the buyer fee, and only the buyer fee.** A rank claim carries the
  5% buyer fee on top of the amount entered, at D32's rate: a $5 claim charges $5.25. It applies
  to every claim, the first of the day and a climb alike, and the day's total (the rank) counts
  the amount entered, never the fee. Until D103 the fee in this bullet had no ruling behind it.
  The engineering default after it (the whole claim booked as platform revenue, with the
  seller-side fee posted against `platform:ranks`) is untouched: D103 neither approves nor
  rejects it. Also not decided by D103: whether a future change to D32 moves the claim fee,
  receipt and tax treatment, and whether a refunded or removed claim returns the fee. The words
  above are kept as written.
- **The three signals (D48)**: paid rank (the ordering), time sold, money earned — the board
  carries all three per row, with concurrency beside hours per D56. Time sold and money earned
  come from the auction plugin's sold slots; **linked-account sales never count (D57)** — only
  slots sold through Ever Now exist in that table, so the rule holds by construction.

## Acceptance scenarios

1. **Given** a seller claiming $10 on `design` (human, no locale), **then** the ledger books a
   $10.50 capture and a settle to `platform:ranks`, and today's `design` human board lists them
   at $10.
2. **Given** a second $5 claim by the same seller the same day, **then** the board shows $15 —
   additive, one row per seller.
3. **Given** a first claim of $4, **then** it is rejected below the entry price and no money
   moves. *(Control: $5 exactly passes.)*
4. **Given** claims on `design` with and without locale `de-be`, **then** the two boards are
   disjoint.
5. **Given** the same idempotency key replayed, **then** the original response returns and the
   ledger holds one capture.
6. **Given** a day rollover, **then** yesterday's claims do not appear on today's board.

## Out of scope

- The board close sweep / winners' history page (D74 §2.9's offset schedule) — read surfaces
  only need the day key.
- Rank-lane soft close (still unruled — noted open in D34).
- The composite board view (D56 keeps it out of MVP).

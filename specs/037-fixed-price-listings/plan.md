# Implementation Plan: Fixed-price listings, hour blocks with seller-set discounts, parallel sales, team billing modes

**Spec**: [spec.md](spec.md)

**Input**: the approved spec (filed as **D122**, amending D9
for fixed-price listings, with D123 for pools); `develop` after spec 033 phase A (the
`time.slot_won` v2 fields this feature fills: `list_price_minor`, `discount_bps`, `block_hours`,
`billing_mode`), spec 034 (workspace listing route, operator windows), spec 030 (`team_member`).

**Approval gate**: passed — every OP default applies (OP-037-1 … OP-037-7).

## Summary

A listing gains a **mode** (`auction` | `fixed_price`). A fixed-price listing has an hourly **list price**,
the one-block offer at list price, and up to five **hour-block offers** with seller-set discounts; it opens
no auction round and is never ratcheted (D9 amended by D122). Buyers take an offer through a new checkout
kind `purchase` (frozen quote: list price, hours, discount, price, buyer fee, total, start) or the direct
lane `POST /v1/sellers/{seller}/purchases`; a purchase is one capture and one block sale settled and
transferred exactly as a buy-now (D01, D40, D92). Fixed-price listings sell on `concurrency` **lanes**. Teams
get a billing mode: `team_rate` now; `per_member` is refused until Feature 039 brings pool settlement.

## Technical Context

**Primary Dependencies**: `crates/plugins/auction` (migrations, `store::record_sale` ratchet skip,
`close_due`/round-opening skip, `decide_purchase` beside `decide_buy_now`, lanes, offers, market read),
`crates/checkout` (`Kind::Purchase`, frozen quote, booking, receipt lines), `crates/plugins/profiles`
(`team_member.rate_minor`/`currency`), `crates/api` (purchase routes, concurrency hand-in, listing bodies
on `PUT /v1/sellers/{seller}/listing` and the workspace route, market read, MCP `get_current_auction`,
OpenAPI + SDK), `apps/web` (listing editor, offers on the profile and buy panel, checkout quote, billing
badge + sentence, receipt).

**Storage**: auction plugin — `p_auction.listing` gains `mode`, `list_price_minor`, `billing_mode`;
new `p_auction.block_offer` and `p_auction.listing_lane`; profiles plugin — `team_member.rate_minor` +
`currency`. Existing listings stay `auction`, byte for byte (FR-001).

**Testing**: real-Postgres money tests with ledger, idempotency and concurrency (constitution VII): A1–A10;
the 100-iteration lane race (US3.3); Stripe TEST via the existing CI checkout job (SC-001); every existing
auction test unchanged (SC-005, A2 control).

**Constraints**: constitution III — exact decimal (`rust_decimal`), offer price rounded DOWN to the minor
unit (FR-008), fees rounded UP (D72 2.6) on the discounted price from `fee_schedule` (D115); D55 — every
offer ≥ $5 on the sale; D89 — no `pricing_mode`, the block is the unit, `tools/check-feature024-d89.mjs`
stays green; D50 §1 — nothing reads `kind` (billing-mode validation reads member rates); constitution I —
the auction plugin reads no profile table (concurrency handed in by the API, FR-017); no new money command
(Capture + Settle + Transfer).

## Constitution Check

| Principle | Plan treatment | Gate |
|---|---|---|
| I. Everything is a plugin | Auction owns mode/offers/lanes; profiles owns member rates; API composes | PASS |
| II. Permissive licences | `rust_decimal` already in the tree (verify) | PASS (verify) |
| III. Money path is privileged | Exact decimal, frozen quote, one capture, existing settle/transfer; ledger + idempotency + race tests | PASS |
| IV. Real-time | `listing.updated` (033) carries the new fields; board/market live price shows the list price | PASS |
| V. Measured performance | One lane row lock per purchase; offers ≤ 6 rows | PASS |
| VI. Spec first | Approved, D122 filed | PASS |
| VII. Done = spec + docs + tests | A1–A10 with controls | PASS |

## Phases (one PR each)

| Phase | Scope | FRs | Proof |
|---|---|---|---|
| **A — backend** | migrations; mode + list price + offers + billing mode on the listing write (console + workspace routes, one store function); ratchet and round skip; lanes; `decide_purchase`; checkout `purchase` + frozen quote + booking; direct purchase lane; market read + MCP; `time.slot_won` fields; `listing.updated` fields (if 033 phase B has landed — else 033 B reads them); member rates; `per_member` refusal | FR-001–FR-020, FR-022–FR-025 (API), FR-026 (data) | A1–A8, A10 on real Postgres; lane race |
| **B — web** | listing editor (mode, list price, offers, discounts, billing mode, member rates, each explained — D44); offers + "Take it now" on the profile / buy panel / board live price; purchase checkout quote with the D89 line; billing badge + sentence on team header, rows, checkout, receipt; receipt itemisation | FR-021, FR-023 (console), FR-025 (web), FR-026 | A9; SSR tests JS off; e2e |

## Assumptions (recorded per "use defaults")

- Lanes: lane 0 is the listing's existing `queue_until`; lanes 1…n-1 are created on demand; lowering
  concurrency keeps running lanes' sales and uses the lower count for new sales.
- `starts_at` under operator windows = the first instant with a free lane AND window capacity (034 FR-039).
- `per_member` is refused everywhere until Feature 039 ships (FR-020, US4.2 sentence); member rates can be
  stored now.
- A provider's prices are seller data, never constants.
- Switching fixed → auction requires the floor in the same write (no silent carry-over).

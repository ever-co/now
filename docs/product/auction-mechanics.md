# Auction mechanics (time lane)

> The canonical statement of these rules is **spec 003**
> ([.specify/specs/003-auction-engine/spec.md](../../.specify/specs/003-auction-engine/spec.md));
> this file is its product-facing digest. The rank lane clears differently — see
> [boards-and-ranking.md](boards-and-ranking.md).

## The engine in one paragraph

Each seller runs **one rolling auction** on their **next** slot (D74 §2.11 — two open auctions for
one person is a scheduling promise Ever Now cannot keep). When the seller is idle (no standing bid, no
running slot) the next slot is **OPEN**: the first buyer to pay the floor wins instantly (buy-now).
The moment a slot is won, the auction for the following slot opens. Bidding **closes before the
slot starts**, leaving a settlement window — twice the block, up to 24 hours (D98 §1) — for
capture, notification and contact exchange (D25). The highest standing bid at close wins. Always (D49).

## The ruleset

| Rule | Ruling |
|---|---|
| One slot in play; one rolling auction per seller | D74 §2.11 |
| Ascending auction; highest bid wins, no pre-emption cap, no long-slot surcharge | D49 |
| A bid is committed money — binding *because* it is prepaid | D1 |
| Buy-now: on an idle seller the first bid at the floor wins immediately | spec 003 US1 |
| Losing bids returned **in full**, every time | D1 |
| Tie does not displace: a bid equal to the standing bid is rejected — the earlier bid was committed first | spec 003 US2 |
| Bid increment: the standing bid **plus 5% or plus $5, whichever is larger**; the $5 step applies below $100; both numbers are configuration | D72 §2.7, D80 |
| Soft close: close = max(scheduled_close, last_leading_bid_time + Q), capped at scheduled_close + E_max | spec 003 |
| **E_max is disclosed on the auction page** — an undisclosed cap is a sniping window; a disclosed one is a circuit breaker | D74 §2.8 |
| The next slot starts at the **actual** close (an extension slides it), plus lead time | spec 003, D36 |
| Floor ratchet: each new auction's floor = the last won bid; floors only go UP | D9 |
| Seller may manually reset the floor — any value **at or above the $5 minimum sale**, next auction only (or the current one while it has no bids); never under committed bidders. A reset under the minimum is refused like the listing, and one already stored is not applied at the boundary | D9, D55 |
| A listing may state a standard price beside its floor. The engine never reads it: it is stated and compared, never charged | D129 |
| Minimum sale **$5**, one config row, humans and agents alike | D50, D55 |
| Blocks come from the fixed preset ladder; nothing below `T_min` = 6 minutes (internal mechanism limit, never shown as a number) | D50 |
| Sellers below the ladder are **listed and linked, not auctioned** — refused at listing time, never at bid time | D47, spec 003 US1.3 |
| Lead time ≤ one slot duration, then advanced to working hours | D36 |
| Every purchase surface carries the **concrete start and end datetime** | D36 |
| A paused seller runs no auction; pause takes effect at the next auction boundary | D43 |
| A pause placed **mid-round is visible while it is pending** — the market projection carries `paused` beside `mode`, the seller's panel says *"takes effect when the current auction closes"* and offers the resume, and the buyer-facing page says it under a bid form that still works | D43 rule 1 |
| Fees are marginal monthly bands: the buyer pays 5% on top (3% above $1,000 bought in the month), the seller 10% out of the price (5% above $1,000 sold); a rank claim carries no fee | D115 |
| Every bid carries an idempotency key and is safe to retry | spec 003 FR-4 |
| The engine reads no `kind` — human and agent auctions are the same auction | D50, spec 003 FR-6 |
| Q, E_max, increments, lead defaults are **configuration**, never literals | spec 003 FR-5 |

## Payment lanes (D1, D15)

| Lane | Blocks | Bid mechanics | Outbid |
|---|---|---|---|
| **Hold** | up to a day, sub-hour blocks included | The current **leader** holds a manual-capture card authorisation; capture at close | Hold released instantly, free |
| **Capture** | week, month | The leader's bid is **fully captured** — the displayed high bid is always settled money; at close the standing capture *is* the payment | Immediate full refund; Ever Now absorbs the ~3% non-returnable processing cost per lead change |

Non-leaders are never charged in either lane. There is no year block (D15). Seller disbursement:
the transfer follows the close of the refusal window plus the tier's guard (D92); a week is paid
out after the week ends and a month in weekly parts (D1). How weekly parts fit D89's rule against
partial refunds when a seller fails part way is open (D112, open point 1).

## Soft close parameters (spec 003)

| Slot size | Quiet period Q | Max total extension E_max |
|---|---|---|
| Hour | 5 min | 15 min |
| Day / week | 10 min | 60 min |
| Month | 10 min | 6 h |

Sub-hour rows are **deliberately unspecified** and must not be guessed; they need design alongside
the clearing-mechanism choice. Below `T_min` = 6 minutes a soft-close ascending
auction is a latency race with no valid parameters — clearing there needs a periodic call auction
or a posted price, which is why the plugin contract must admit non-auction and batch-clearing
strategies (D50 §6, D21).

## Lead time and the displayed datetime (D36)

`max_lead_time ≤ slot_duration`, measured from auction close, then advanced to the seller's next
working availability. Validated at profile-save. `slot_duration` means the purchasable **block**,
never the rate's denominator (a $/ms-quoting seller of 13-minute blocks gets a 13-minute ceiling).

The buyer's wait has three terms — time to auction close + the queue of slots already sold + lead
time — and D36 bounds only the third. Therefore **every purchase surface** (bid sheet, buy-now, MCP
tool response, API) must show the concrete start and end datetime computed across all three terms;
a relative phrase is a defect. The datetime is a commitment at purchase; a later shift (a pause
under D43, an early end) is a **notification, never a silent correction** (D36, spec 003 US0).

Authorisation-window check: max hold = auction duration + E_max; hour ≈ 1 h 15 m and day ≈ 25 h
both clear the shortest merchant-initiated window (4 d 18 h) with wide margin; capture-lane slots
hold nothing (D36).

## Close, settlement and acceptance (D25)

- **Instant acceptance is the default**: top bid at close wins, slot sold.
- **Screened mode** exists and is **publicly badged** (with acceptance rate and typical response
  time); a Screened seller who does not respond within the settlement window has accepted —
  **silence accepts**. Screened mode is defined and not built (D25 §2).
- **Refusal is a seller cancellation**: full refund to the buyer, a strike to the seller. *Pause is
  for absence, refusal is for objection, and refusal costs something.*
- **No runner-up cascade** — every loser has already been refunded, so a refused slot goes unsold
  and the next auction opens normally.
- Buyer note: free text with links allowed, **no file uploads**; context, never a brief (D25 §4,
  D16).
- Buyer cancellation: **free before slot start, none after** (D74 §2.10).

## Deterrence and edge behaviour

- **Deterrence bids are accepted as-is** (D49): a buyer may bid high to lock a seller out. Safe
  because the seller chose the exposure (D44), the D9 ratchet makes the deterring bid the new floor
  (the deterrer pays it forever), and D34's daily boards keep the site alive regardless. Capping
  pre-emption would mean the highest bid sometimes loses — rejected.
- **Zero-bid close**: seller reverts to idle; buy-now available at the ratcheted floor; no money
  moves. Opt-in "auto-reduce if unsold" nudge exists, OFF by default (D9.3).
- **Races** (spec 003 US5): two simultaneous bids → exactly one leads; the ledger never shows two
  holds for one slot; a replayed idempotency key returns the first result; a close racing a last
  bid resolves to one of the two consistent states.
- Bid amounts are public; bidder identities hidden, with a later opt-in to be named (D74 §2.14). The
  seller sees who bids on their own auction (D25).

## Sources

- Canonical: [spec 003 — auction engine](../../.specify/specs/003-auction-engine/spec.md)

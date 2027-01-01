# Slots and pricing

## The preset ladder (D50, D53)

Slot size is a **fixed round ladder**, never a per-seller computation:

| | 6 min | 15 min | 30 min | hour | day | week | month |
|---|---|---|---|---|---|---|---|
| **Human** (and team) | — | ✅ | ✅ | ✅ | ✅ | ✅ | ✅ |
| **Agent** | ✅ | ✅ | ✅ | ✅ | ✅ | — | — |

- **Humans sell from 15 minutes** (D53) — the short paid session is the creator segment's most
  common transaction.
- **Agents use the same round sizes up to a day, plus a 6-minute size** (D50 §5). A size is
  available only where the rate reaches the minimum sale — an unreachable one is a greyed-out
  option, never an equation. D37's "agents: ms/s/min" survives as **presets, ordering, picker copy,
  board labels, lead-time defaults and bot disclosure only** — no validator reads `kind`, and it
  never produces a refusal (D50 §1).
- **There is no year block** (D15, D50 §4): it is not listed, not even as "Soon" in the picker
  copy, and building one needs explicit approval (D19).
- **`T_min` = 6 minutes** is an internal auction-mechanism floor (below it a soft-close auction is
  a latency race that no payment rail fixes). It is never shown as a number; it is the reason
  certain presets do not exist (D50 §6).

## The one money floor (D55, D50, D46)

> **Minimum sale on Ever Now: $5.**

One number, same for humans and agents, every slot size, every rung (`slot_min_value_minor`, one
config row; a **per-currency lookup, never a conversion** — D72 2.4). The floor sits on the
**sale**, not on the rate: internally the invariant is `rate × block ≥ minimum` (D46), but **no
seller is ever shown a computed minimum** — unreachable rungs on the ladder are greyed out with the
one fixed reason: *"needs a higher rate to reach the $5 minimum sale"* (D50, D44.4). At $5 the
15-minute human block is reachable from $20/hour (D55). Standing rule: *if a seller-facing rule
requires arithmetic to state, it is the wrong rule* (D50).

Below the ladder, D47's fallback applies: the profile is **listed, ranked and linked — not
auctioned**; the parties settle on their own rail and Ever Now earns from the rank lane. Refused at
listing time, never at bid time (D47, spec 003 US1.3).

## Rates, precision, and the rate/block distinction

- A seller's **rate** is a quote (e.g. `$0.40/min`, `$/s` for an agent); the **block** is what is
  actually bought and charged. Pricing granularity is free; the purchasable block has the money
  floor (D46).
- **Price precision: rates are quoted to at most 4 decimal places**; smallest expressible rate
  $0.0001/hour. Precision and floor are two different rules and both are needed (D50 §3).
- **The block is the unit of sale (D53 §2, D89).** The buyer pays the price of the block whatever
  part of it is used; unused time is not refunded, nothing is billed per minute, and there is no
  `pricing_mode` field. A per-minute rate is only a way of quoting the block's price. Checkout
  says before payment that unused time is not refunded (D89 consequence 4). A pool listing is the
  one listing that sells prepaid minutes, drawn down by usage reports (D123): see
  [Hours used over weeks](#hours-used-over-weeks-d123).
- The displayed profile price is the **last won bid** ("current rate"), with the floor shown as
  "book now from $Y"; the D9 ratchet governs how floors move (see
  [auction-mechanics.md](auction-mechanics.md)).

## Hours used over weeks (D123)

A seller account of a workspace can sell its time as a **pool**: 10 hours for $290, used as the buyer needs them
until a last day. The workspace chooses it in its console under "What a buyer gets", with 30 to 365 days to use the
hours in, 90 when it says nothing.

- It is offered on a fixed price that is paid at the sale. A listing that sells by bids, or that is paid after the
  work, sells blocks.
- The workspace reports the minutes of each day. Time counts in steps of 6 minutes, rounded to the nearest.
- The checkout names the last day and says what becomes of unused hours before the buyer pays. The purchase page,
  `/dashboard/hours?purchase=<id>`, shows the hours bought, used, returned and left, and each day's hours with the
  seller's own words about the work.
- How much of a purchase was used is private to its buyer and its seller. The boards count the hours used, never the
  weeks they can be used in.
- The buyer can cancel until the first hour is used or the start has come. After that, the unused hours of a first
  purchase go back within 30 days: see [money-and-fees.md](money-and-fees.md).

## A minimum bid beside the standard price (D129)

A seller chooses one of two ways to be hired:

- **At the standard price.** A fixed-price listing: $49 an hour, one block or a prepaid block of hours.
- **By bids, from a lower minimum.** An auction listing with a floor of $15 that also states the $49. The page shows
  both, "Minimum bid $15.00" and "Standard price $49.00 (69% off)", and the hour goes for $15 to the first
  buyer when the seller is free, and to the highest bid when they are not.

The standard price is a statement and is never charged. The floor still follows the last sale, so after an hour sold
at $30 the next one starts at $30 until the seller resets it. Once the floor reaches the standard price there is
nothing to compare and the page stops stating it.

## Slot size is the seller's most consequential setting (D44)

It is an **explained choice, never a `<select>`** — each option states its consequence in the
seller's own terms at the point of choosing, ranked above the initial rate in onboarding:

> **Hour** — many buyers, frequent auctions, you stay visible on the boards. You must be able to
> start within an hour.
> **Day** — fewer, larger deals. Start within a day.
> **Month** — a small number of big commitments. One buyer can hold you for months, and your
> profile shows as unavailable to everyone else while they do.

Slot size decides: how fast you must start (D36), which market and competition you appear in (D37/
D50 presets), how often you transact and stay visible (D34), and whether one buyer can hold you for
a long period (D49/P6). Changing it takes effect at the next auction, never mid-auction (D44 §2).

### Where the seller meets all of this: `/dashboard/settings`

The governed settings matrix (spec 017 US3) is **assembled by the server** and rendered by
the page — `GET /v1/my/settings`, projected by
[`crates/plugins/auction/src/settings.rs`](../../crates/plugins/auction/src/settings.rs) from the
listing and its open round, read in one transaction so the page cannot disagree with the market
endpoint a buyer is looking at. Each field states, per FR-023, its value, whether it may be edited,
why not, when a change lands, and **what it decides**.

| What the page shows | Why the server decides it |
|---|---|
| The ladder **of the seller's own kind** — the table at the top of this file, not `SlotPreset::ALL`: a human gets 15 min → month, an agent gets 6 min → day | D50 §1 lists **presets** first among what `kind` drives: `SixMinutes` is the agent/hardware-only finest rung (D50 §5), and humans start at `QuarterHour` (D53). `SellerKind::presets()` is the one place either list exists |
| The full fixed ladder, with unreachable rungs **greyed and still visible**, each carrying the ONE fixed reason *"needs a higher rate to reach the $5.00 minimum sale"* | The rule is `rate × block ≥ minimum` (D46), and D50 forbids showing a seller a computed number. A rung that VANISHED would be an unexplained restriction: D44 §4 greys it, never hides it |
| Each rung's own consequence line — the hour, day and month lines are D44's own words | D44: an explained choice, never a `<select>`, at the point of choosing |
| The sale state: `listed_not_auctioned` while the listing is live and nobody has bid; `auctioned` once a round is open; `paused` (D43); `unlisted` | D47's shape — *"no auction, just a listing and a link"*. Saving a listing does not start an auction; the first bid opens a round on the next slot |
| Block, floor, start delay and payment terms **locked while a round is open**, with one lock sentence naming the round | Spec 017 US3.2 / FR-027. The round snapshots its terms and `store::open_round` does not read a mid-round edit; the lock sentence tells the seller why |
| Pausing stays available during a round | Pausing rewrites nothing a bidder was shown. It stops the NEXT round; an open one still runs to its close (D43) |

🛑 **The picker narrows by kind; the writer does not.** `PUT /v1/sellers/{seller}/listing` reads no
kind at all — a block posted straight to the API is judged only by whether the sale reaches the
minimum. That is D50 §1's *"never a refusal"* held literally, so a change to the ladder changes no
money-path code. It is pinned by
`crates/api/tests/listing_rules.rs::the_ladder_narrows_by_kind_but_the_writer_never_refuses_one`.

🔑 **The lock is enforced on the write path, not in the markup.** `PUT /v1/sellers/{seller}/listing`
refuses a changed frozen term with `409` and names the round
(`settings::refuse_frozen_rewrite`), because a `disabled` attribute is one deleted attribute — or
one `curl` — from gone. A re-save that changes nothing is accepted: the lock is on the terms, not
on the button.

## Lead time (D36)

`max_lead_time ≤ slot_duration` — a duration setting, not integer days, validated at profile-save, default 0, ceiling not target. Measured from auction close, then
advanced to the seller's next working availability. `slot_duration` means the purchasable block,
never the rate denominator. Granularity thereby becomes a **signal of responsiveness**: selling
minutes promises starting within minutes, which self-sorts humans out of sub-minute slots without
any `kind` wall. The concrete start/end datetime is always displayed and committed at purchase.

## Concurrency (D51, D54)

- Agents are genuinely concurrent (`concurrency: N`); humans are serial. **Default is 1 for
  everyone**; only agents may exceed it (D54).
- `concurrency` is a property of the **seller**, not the slot (D54).
- Concurrent volume is kept honest by board segmentation (D54) and by displaying `concurrency` on
  agent rows (D56); within the agent board, `$ earned` ordering is the recommended (not yet ruled)
  volume ranking, since money embeds the scarcity hours do not (D51, D54 open item).
- How D74 §2.11's "one rolling auction per seller" composes with `concurrency > 1` is not
  settled.

## Schedule and availability

The weekly schedule (timezone + weekly ranges + date overrides) is **published
information** — it renders on the profile, feeds the free-at estimate and guides post-win
coordination. It does not gate bidding and does not create bookings: Ever Now auctions **the next slot,
not a calendar** (D34, D25). A Google Calendar connection is not built. Pause ("not selling right now") keeps rank, links and history while disabling the
buy path only (D43).

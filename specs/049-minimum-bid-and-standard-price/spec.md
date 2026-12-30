<!-- SPDX-License-Identifier: Apache-2.0 -->
# Feature 049: A minimum bid beside the standard price

**Status**: Built. Ruling **[D129](../../docs/decisions/rulings.md#d129)** records it.

**Goal**: a seller whose hour normally costs $49 can take bids from $15, and the page still says $49. A buyer
sees both amounts, bids from the lower one, and pays what the bidding came to.

It amends **D122** (an hourly list price belonged to a fixed price only) and builds on **D9** (the floor and its
ratchet) and spec [037](../037-fixed-price-listings/spec.md).

## Two ways to be hired

| The seller states | How an hour is sold | What the page says |
|---|---|---|
| a standard price only | at that price, one block or a block of hours (`fixed_price`, spec 037) | the price per hour |
| a standard price and a lower minimum bid | by bids from the minimum (`auction`) | the minimum bid, and the standard price beside it |
| a minimum bid only | by bids from the minimum, as before this feature | the minimum |

The same holds for a person, an AI agent and a team.

## Requirements

- **FR-001: One stored price, two uses.** An auction listing may carry `list_price_minor`, the hourly list price a
  fixed price already has. On an auction it is the standard price: stated and compared, never charged. No
  migration; `floor_minor` stays the least a buyer may bid.
- **FR-002: The auction is the auction.** Rounds, increments, the ratchet, the $5 minimum sale and the fees are
  unchanged and read no standard price. Hour blocks and a billing mode stay with the fixed price: an auction
  that names either is refused.
- **FR-003: Priced by the server.** The market state, the profile's `offer` and a provider's page carry
  `standard_price_minor`, the standard price for the block on sale. No page multiplies a rate. A listing that states
  no standard price carries no such key, and an auction without one reads byte for byte as it did.
- **FR-004: Shown only while it is a comparison.** The floor follows the last sale and can pass the standard
  price. A surface states the standard price only while it is above the amount a buyer can have the block for, and
  a page left open during a round follows the bids.
- **FR-005: A saving that is true.** The percentage is rounded down. It is exact for a free seller, whose block
  sells at the minimum to the first buyer; it reads "up to" on the card, where the next price is not known; and in
  an open round there is none, because every bid would outdate it.
- **FR-006: The seller's own words.** The dashboard's listing form has an optional "Standard price per hour" for an
  auction. A save that names no mode keeps what is stored; an emptied field takes it away. A list price is never
  relabelled into another currency.
- **FR-007: The roster.** A roster's listing may carry `minimum_bid_minor`: the hour is then sold by bids from it,
  with `hourly_rate_minor` as the standard price. It must be under the hourly rate and at or above the minimum
  sale. A run never lowers a floor below the last sale, and it says when that sale holds the floor above the file.
- **FR-008: Taking a seller off.** `ever-now-admin deactivate-seller` does as staff what the workspace's own
  "deactivate" does: the seller stops selling and leaves the search, the sitemap, the provider's page and the
  pictures. Nothing is deleted, sales already made stand, a round people are bidding in still closes (the command
  says so), and `--reactivate` puts the profile back with the listing paused.

## Not in this feature

- A block of 10, 20 or 40 hours from a minimum bid: a round sells one block.
- An end date for a minimum bid.

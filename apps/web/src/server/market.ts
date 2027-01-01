// SPDX-License-Identifier: Apache-2.0
import type { FeeBand } from "../money-input";
/**
 * Server-only seller-market data.
 *
 * Talks to the Rust API rather than to Postgres directly, for the same reason `board.ts` does: the
 * API owns the queries and the auction engine owns the truth about what is for sale. This module is
 * a typed fetch, nothing more.
 *
 * The field names are snake_case because that is the wire contract of `/v1/sellers/{seller}/market`
 * (the board endpoint predates it and speaks camelCase; this one does not). The types below are the
 * contract transcribed, not invented — where the page needs something the contract does not carry,
 * the gap is noted at the use site rather than papered over here.
 */

import type { KindSource } from "../profile/kind";
import type { TrialOffer } from "../trials/application";

const API = process.env.EVER_NOW_API_URL ?? "http://127.0.0.1:8080";

/**
 * The concrete slot being sold: exact start and end, RFC3339.
 *
 * D36: every purchase surface carries the concrete start and end datetime — a
 * relative phrase is a defect. The renderer enforces the consequence: **no purchase control ever
 * renders without this**. It is typed optional not because the contract allows omitting it, but so
 * the renderer must prove it handles absence — a malformed upstream response must degrade to "no
 * purchase", never to a buy button with no date on it.
 */
export type Slot = {
  /** RFC3339, UTC. */
  readonly start: string;
  /** RFC3339, UTC. */
  readonly end: string;
};

/** Fields every mode carries. Money is minor units — an integer on the wire, never a float. */
type MarketBase = {
  readonly seller: string;
  /** The trial they offer (spec 040); absent when they offer none. */
  readonly trial?: TrialOffer;
  readonly floor_minor: number;
  /** ISO 4217, e.g. "USD". */
  readonly currency: string;
  /**
   * The seller's standard price per hour, when they sell by bids from a lower floor and state one
   * (spec 049). Absent on an auction that states none.
   */
  readonly list_price_minor?: number | null;
  /** The same price for the block on sale: the figure the floor and the bids compare with. */
  readonly standard_price_minor?: number | null;
  readonly slot?: Slot | null;
  /**
   * What decided the slot's start (spec 034 FR-042, FR-043): the queue of slots already sold, an
   * auction's close, or — for a profile that sells into operator windows — the first free window.
   * Optional so an older payload renders exactly as before.
   */
  readonly starts_kind?: "queue" | "auction_slot" | "operator_slot";
  /**
   * The sentence to show when an operator-slot profile has no free window in the horizon
   * ("No start available in the next 14 days"); `slot` is then null and nothing is for sale.
   */
  readonly no_start?: string | null;
  /**
   * Whether the seller has pressed pause — their INTENTION, which is not the same thing as
   * `mode` (D43).
   *
   * With no round open the two agree and this looks redundant. Mid-round they do not, and that
   * is the whole reason the field exists: a pause may not cancel a live auction with standing
   * bids, so it takes effect at the next boundary and `mode` correctly stays `auction` until
   * then. Without this field, nothing on the wire tells "not pausing" apart from "paused, and
   * waiting" — the seller presses the button, the API answers 204, and every surface goes on
   * saying "Live auction" with a bid form under it.
   *
   * Optional in the type so an older payload degrades to "not pausing" rather than to
   * `undefined` rendered at a reader.
   */
  readonly paused?: boolean;
  /**
   * Whether the money is released only AFTER the slot happened (D40's paid-after-work tier).
   *
   * `crates/plugins/auction/src/service.rs` has sent this on both market payloads for as long as
   * the tier has existed, and this type did not declare it — so the only surface that could read
   * it was the markdown projection, which was composed in untyped JavaScript in `serve.mjs` and
   * did. For months the machine-readable twin told a buyer "money is released only after the slot
   * happened" and the page a person actually reads said nothing about escrow at all. That is the
   * exact asymmetry D73 forbids, and it survived because a field the type does not declare is a
   * field no typed renderer can render.
   *
   * Optional for the same reason `paused` is: an older payload degrades to "not stated" rather
   * than to `undefined` reaching a reader. Absence is rendered as silence, never as "no escrow" —
   * this is a disclosure, and inventing its negative would be worse than omitting it.
   *
   * Sent on BOTH branches of `market_state` (`crates/plugins/auction/src/service.rs`). Two
   * branches added this field on the same day, in different positions, so git merged both
   * declarations without ever seeing a conflict — `tsc` caught it, nothing else would have.
   */
  readonly escrow?: boolean;
  /**
   * **What the seller IS — `human` or `agent` (D54), or absent when nobody has said.**
   *
   * The field whose absence let a seller page describe an agent as a `Person`. Every projection
   * of a seller — the HTML card, the market panel, the markdown twin and the JSON-LD — read the
   * kind off the profile CARD, and `/v1/profiles/{handle}` answers 404 for a seller who never
   * wrote one. That is the whole seeded corpus, and it is every seller in their first hour. So on
   * the pages where the only payload was this one, the species was simply unavailable, and three
   * renderers each defaulted it to "human" independently.
   *
   * The API resolves it once (`crates/api/src/seller_kind.rs`): the seller's write-once
   * declaration if they wrote a card, else the segment of the first board they ever paid onto —
   * the same fallback the board rows have used all along, finally readable by the page the rows
   * link to.
   *
   * **Optional, and absence is silence.** A seller who has declared nothing and ranked nowhere
   * carries no `kind` at all, and every reader must render that as "not stated" rather than as
   * `human`. Never widen this to `string` with a default; `~/profile/kind` is the only place that
   * turns this value into a word.
   */
  readonly kind?: string | null;
  /**
   * Which of the two statements `kind` is: `declared` (the seller said so) or `boards` (Ever Now has
   * been listing them in that segment). D62 §2 makes kind one of the four facts an agent-readable
   * profile must carry *traceably*; the markdown twin renders the difference.
   */
  readonly kind_source?: KindSource | null;
};

/**
 * The seller is idle: the first buyer to pay the floor wins instantly (buy-now, spec 003 US1).
 */
export type BuyNowMarket = MarketBase & {
  readonly mode: "buy_now";
  /**
   * What the buyer is actually charged at the floor — the floor plus the 5% buyer fee (D32).
   * Sent by the server so the page never computes a fee; a fee computed in two places disagrees
   * eventually, and this one is money.
   */
  readonly charged_at_floor_minor: number;
  /**
   * The BUYER FEE rate, in basis points: 5% is `500` (D32).
   *
   * On this lane it is what makes a live total possible: next to "A 5% buyer fee is added on top
   * of a winning bid" the panel shows the total BEFORE the buyer presses Place bid, as the idle
   * lane, rendered by the same component, does ("Price $20.00 · You'll be charged $21.00"). One
   * product, one answer to when a buyer learns what they will pay.
   *
   * Optional, like the increment rate and for the same reason: an older payload degrades to a
   * panel that names the percentage without following the amount box, never to a total this page
   * invented.
   */
  readonly buyer_fee_bps?: number;
  /** D115's buyer schedule: `buyer_fee_bps` is its Starter rate, for a buyer new this month. */
  readonly buyer_fee?: FeeBand;
  /** The block being sold, as a duration in nanoseconds (time is the only unit, D31). */
  readonly block_nanos: number;
};

/** A live ascending auction on the seller's next slot. */
export type AuctionMarket = MarketBase & {
  readonly mode: "auction";
  /** Auction identifier. */
  readonly auction: string;
  /** The standing high bid, or null when the auction has no bids yet. */
  readonly leader_amount_minor: number | null;
  /** The least the next bid may be — increment policy applied server-side (D72 2.7). */
  readonly minimum_next_bid_minor: number;
  /**
   * The increment RATE, in basis points: 5% is `500` (D72 §2.7's shape, D80's number).
   *
   * The panel showed the minimum above as a bare output, so a bidder could see what THIS bid must
   * reach and had no way to work out what the step after theirs would be. A ladder whose next
   * rung is unknowable is the opacity an ascending auction must not have — and it is the half of
   * D80 that no public surface stated: `/pricing` and `/sell` carry the rule, the page where the
   * money is actually committed did not.
   *
   * Basis points because a rate is read by a person here: `0.05` crossing JSON as a float renders
   * as "5.000000000000001%" often enough to matter, and 500 ÷ 100 is 5 in integer arithmetic.
   *
   * Optional for the same reason `paused` and `escrow` are: an older payload degrades to a panel
   * that states the minimum without the rule, never to `undefined%` reaching a reader.
   */
  readonly increment_rate_bps?: number;
  /**
   * …and the floor under that rate, in minor units (D80: $5).
   *
   * The floor is what actually governs almost every auction on this market: 5% of $100 is exactly
   * $5, so below three figures the percentage never binds and the ladder is a flat $5 step. Both
   * numbers are stated because either one alone describes a different auction.
   */
  readonly increment_floor_minor?: number;
  /**
   * What the minimum next bid would COST — the minimum plus the buyer fee, server-computed.
   *
   * The first paint has to be right without any script, so the number a reader sees before
   * hydration is the server's own `charged_for`, not the client's arithmetic. The rate below is
   * what keeps it right as the amount box changes.
   */
  readonly charged_at_minimum_minor?: number;
  /**
   * The BUYER FEE rate, in basis points: 5% is `500` (D32).
   *
   * On this lane it is what makes a live total possible: next to "A 5% buyer fee is added on top
   * of a winning bid" the panel shows the total BEFORE the buyer presses Place bid, as the idle
   * lane, rendered by the same component, does ("Price $20.00 · You'll be charged $21.00"). One
   * product, one answer to when a buyer learns what they will pay.
   *
   * Optional, like the increment rate and for the same reason: an older payload degrades to a
   * panel that names the percentage without following the amount box, never to a total this page
   * invented.
   */
  readonly buyer_fee_bps?: number;
  /** D115's buyer schedule: `buyer_fee_bps` is its Starter rate, for a buyer new this month. */
  readonly buyer_fee?: FeeBand;
  /** When bidding is scheduled to close. Soft close may extend it… */
  readonly scheduled_close: string;
  /** …but never past this. Disclosed, because an undisclosed cap is a sniping window (D74 2.8). */
  readonly hard_cap: string;
};

/** Not selling right now (D43). Shape matches buy-now; nothing is purchasable. */
export type PausedMarket = MarketBase & {
  readonly mode: "paused";
  readonly charged_at_floor_minor: number;
  readonly buyer_fee_bps?: number;
  /** D115's buyer schedule: `buyer_fee_bps` is its Starter rate, for a buyer new this month. */
  readonly buyer_fee?: FeeBand;
  readonly block_nanos: number;
};

export type Market = BuyNowMarket | AuctionMarket | PausedMarket;

/**
 * How a team's price is meant (spec 037 FR-021): the mode, and the badge and sentence every surface
 * prints identically — `null` badge and sentence where the settlement cannot honour the mode.
 */
export type Billing = {
  readonly mode: string;
  readonly badge: string | null;
  readonly sentence: string | null;
};

/**
 * One offer of a fixed-price listing (spec 037 FR-025), priced by the server: the page never
 * multiplies a list price, applies a discount or adds a fee itself.
 */
export type FixedOffer = {
  /** `block` (one block at list price) or `hours:<n>`: what a purchase names. */
  readonly offer: string;
  /** Whole hours for an hour block; `null` for the one-block offer. */
  readonly hours: number | null;
  readonly block_minutes: number;
  /** The seller's discount in basis points: 10% is `1000`. */
  readonly discount_bps: number;
  /** The price after the discount, before the buyer fee. */
  readonly price_minor: number;
  readonly currency: string;
  /** What a buyer new this month is charged: the price plus the buyer fee (D115). */
  readonly charged_at_price_minor: number;
  /** `false` when the offer cannot be bought; `reason` then says why, in the server's words. */
  readonly available: boolean;
  readonly reason?: string | null;
  /** When this offer would start and end if bought now; `null` when nothing can start. */
  readonly slot: Slot | null;
};

/**
 * A fixed-price listing (spec 037): a list price per hour and up to five hour blocks, bought
 * outright, no auction. `mode` is `paused` while the seller has paused selling, so this type is
 * told apart from the auction modes by `listing_mode`, never by `mode` (see {@link isFixedPrice}).
 * It carries no `floor_minor`: a fixed price has no floor.
 */
export type FixedPriceMarket = Omit<MarketBase, "floor_minor"> & {
  readonly mode: "fixed_price" | "paused";
  readonly listing_mode: "fixed_price";
  /** The list price per hour, or `null` when the seller set none yet (nothing is for sale). */
  readonly list_price_minor: number | null;
  readonly block_nanos: number;
  readonly offers: readonly FixedOffer[];
  readonly buyer_fee_bps?: number;
  readonly buyer_fee?: FeeBand;
  /** How a team's list price is meant (FR-021), with the badge and sentence to show for it. */
  readonly billing?: Billing | null;
  /** The no-refund-for-unused-time line every purchase shows before payment. */
  readonly block_is_what_you_bought?: string;
  /** How many sales can run at once (FR-016). */
  readonly lanes?: number;
};

/** Any seller's market: an auction-family one, or a fixed-price one. */
export type AnyMarket = Market | FixedPriceMarket;

/**
 * A market, or `null` when nobody lists time under this handle.
 *
 * `null` rather than a thrown error, for the same reason `boardForTag` distinguishes the two:
 * an unregistered handle is a PRODUCT state — the page renders "@handle is available" (a
 * handle-shaped 404 is a sales surface) — while a real upstream failure
 * still throws and surfaces as the error it is. The distinction was missed here first: an
 * unknown-but-valid handle 500'd, found by probing the deployed page, not by the suite.
 */
export async function marketForSeller(handle: string): Promise<AnyMarket | null> {
  const url = `${API}/v1/sellers/${encodeURIComponent(handle)}/market`;
  const response = await fetch(url, { headers: { accept: "application/json" } });
  if (response.status === 404) return null;
  if (!response.ok) {
    throw new Error(`market for ${handle}: upstream returned ${response.status}`);
  }
  return (await response.json()) as AnyMarket;
}

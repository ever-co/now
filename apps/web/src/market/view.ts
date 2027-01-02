// SPDX-License-Identifier: Apache-2.0
/**
 * The seller market view — fixture JSON in, markup out.
 *
 * This is a string renderer rather than a Solid component, deliberately, for two reasons that are
 * both about keeping one source of truth:
 *
 *  1. **The tests must render the real markup from fixture JSON** — including the absence case
 *     (no slot ⇒ no purchase control, ruling D36) with its known-good control. The test setup has
 *     no Solid compiler, and wiring one in to test markup would test the compiler as much as the
 *     view. A pure function returning HTML is testable exactly as it ships.
 *  2. **The route is runtime-free.** Nothing hydrates this markup — the plain market script patches
 *     it by selector, the same way the board's patcher does. A component tree that exists only on
 *     the server buys nothing over a string here; the route embeds this via `innerHTML`.
 *
 * Everything interpolated is escaped. The handle comes from the URL and the rest from the API, and
 * "the API is trusted" is exactly the assumption an escaping bug hides behind.
 *
 * ## The one rule this file enforces structurally
 *
 * **No purchase control without the concrete slot datetime (D36).** The buyer
 * must see the exact start and end they are committing money to *before* the control that commits
 * it. A market payload without a slot renders an honest "nothing is for sale" note — never a bid
 * button. The test suite holds this as an absence assertion with a control (constitution VII).
 */

import { type CheckoutPanel, renderCheckout } from "../checkout/view";
import { D115_BUYER, type FeeBand, percentLabel } from "../money-input";
import { KIND_BADGE, sellerKind } from "../profile/kind";
import type { AnyMarket, FixedOffer, FixedPriceMarket, Market, Slot } from "../server/market";
import { buyable, isFixedPrice } from "./fixed";
import { standardPrice } from "./standard";

/** Minimal HTML escaping for text and attribute positions (attributes are always double-quoted). */
export function esc(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

/**
 * Minor units to display text, by digit math — the integer never becomes a float, same rule as the
 * live patcher. Non-USD currencies render as "12.34 EUR": explicit beats a wrong symbol.
 */
export function moneyMinor(minor: number, currency: string): string {
  const negative = minor < 0;
  let digits = String(Math.abs(minor));
  while (digits.length < 3) digits = `0${digits}`;
  const whole = digits.slice(0, -2).replace(/\B(?=(\d{3})+(?!\d))/g, ",");
  const cents = digits.slice(-2);
  const amount = `${whole}.${cents}`;
  if (currency === "USD") return `${negative ? "-$" : "$"}${amount}`;
  return `${negative ? "-" : ""}${amount} ${currency}`;
}

/**
 * An RFC3339 instant as "YYYY-MM-DD HH:MM UTC", by slicing — no Date, no locale, no timezone
 * arithmetic. The API sends UTC (`Z`); rendering the string it sent cannot disagree with it. The
 * plain market script formats patches with the identical rule, so a patched value is
 * indistinguishable from a server-rendered one.
 */
export function utcStamp(iso: string): string {
  if (!/^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/.test(iso)) return iso;
  return `${iso.slice(0, 10)} ${iso.slice(11, 16)} UTC`;
}

/** The slot commitment as one readable range; same-day slots compress to one date. */
export function slotRange(slot: Slot): string {
  if (slot.start.slice(0, 10) === slot.end.slice(0, 10)) {
    return `${slot.start.slice(0, 10)} ${slot.start.slice(11, 16)}–${slot.end.slice(11, 16)} UTC`;
  }
  return `${utcStamp(slot.start).replace(" UTC", "")} → ${utcStamp(slot.end)}`;
}

/**
 * The three rungs of the ladder whose duration is WORKING time, not calendar time.
 *
 * `SlotPreset::duration` (`crates/core/src/slot.rs`) defines day, week and month as **8, 40 and
 * 176 hours** — "a seller selling 'a day' is selling a working day, not a rotation of the planet".
 * The arithmetic below divides by 24 and by 7, which is calendar arithmetic, so it renamed every
 * one of those three rungs as a smaller unit: 8 h read as "8-hour block", 40 h as "1.7-day block",
 * and a MONTH — the largest commitment anyone can buy — as **"1-week block"**, on the page a buyer
 * pays from. A label is not decoration here; it is the description of what the money buys.
 *
 * The Rust board already refuses this exact mistake, and refuses it the same way: `preset_key`
 * (`crates/api/src/board.rs`) matches the ladder's exact nanosecond values rather than deriving a
 * unit from them, under a test named `preset_keys_cover_the_ladder_and_refuse_to_round`. The
 * working-hour count rides along in the label because "1-month block" on its own invites a buyer
 * to read a calendar month — 730 hours — into a 176-hour commitment.
 *
 * The four short rungs (6 min, 15 min, 30 min, 1 hour) need no entry: they are ordinary clock
 * time and the arithmetic already names them exactly. Anything off the ladder keeps falling
 * through to that arithmetic, which at least describes the duration it was handed; what it can no
 * longer do is take a real rung and call it something the product does not sell.
 */
const WORKING_TIME_BLOCKS = new Map<number, string>([
  [28_800_000_000_000, "1-day block (8 working hours)"],
  [144_000_000_000_000, "1-week block (40 working hours)"],
  [633_600_000_000_000, "1-month block (176 working hours)"],
]);

/**
 * A block duration for humans. The wire carries nanoseconds because time is the only unit (D31);
 * a person reads "1-hour block", not 3.6e12 of anything.
 */
export function blockLabel(nanos: number): string {
  const workingTime = WORKING_TIME_BLOCKS.get(nanos);
  if (workingTime !== undefined) return workingTime;
  const minutes = nanos / 60_000_000_000;
  if (minutes < 60) return `${round(minutes)}-minute block`;
  const hours = minutes / 60;
  if (hours < 24) return `${round(hours)}-hour block`;
  const days = hours / 24;
  if (days < 7) return `${round(days)}-day block`;
  if (days < 28) return `${round(days / 7)}-week block`;
  return `${round(days / 30)}-month block`;
}

function round(value: number): string {
  return (Math.round(value * 10) / 10).toString();
}

/** True when the payload carries a usable slot commitment. */
function hasSlot(market: Market): market is Market & { slot: Slot } {
  return Boolean(market.slot?.start && market.slot.end);
}

/**
 * The slot commitment, rendered prominently and BEFORE the purchase control in document order —
 * the buyer reads what they are committing to, then commits (D36).
 */
function slotCommitment(slot: Slot, startsKind?: Market["starts_kind"]): string {
  // An operated profile starts work in its operators' windows (spec 034 FR-042): the line leads
  // with when the work STARTS, which is the fact that changes from one buyer to the next.
  const label = startsKind === "operator_slot" ? "Starts:" : "Your time, exactly:";
  return `
    <p class="slot-commitment" data-slot${startsKind ? ` data-starts-kind="${esc(startsKind)}"` : ""}>
      <span class="slot-label">${label}</span>
      <strong class="slot-range" data-slot-range data-start="${esc(slot.start)}" data-end="${esc(slot.end)}">${esc(slotRange(slot))}</strong>
    </p>`;
}

/**
 * Whether this panel renders a purchase control: a market that is not paused, with a concrete slot
 * to commit to (D36). The ONE predicate — `renderMarket` branches on it, and the profile header's
 * "Hire" is a link only when it holds (spec 038 FR-001), so the call to action can never lead to a
 * panel with nothing to press.
 */
export function offersPurchase(market: Market): market is Market & { slot: Slot } {
  return market.mode !== "paused" && hasSlot(market);
}

/**
 * {@link offersPurchase} for any market: a fixed-price listing offers a purchase when it is selling
 * and at least one of its offers can be bought with a concrete start (D36, spec 037 FR-025).
 */
export function anyOffersPurchase(market: AnyMarket): boolean {
  if (!isFixedPrice(market)) return offersPurchase(market);
  return market.mode === "fixed_price" && market.offers.some((offer) => buyable(market, offer));
}

/** {@link noPurchaseReason} for any market, in the fixed-price panel's own words. */
export function anyNoPurchaseReason(market: AnyMarket): string | null {
  if (!isFixedPrice(market)) return noPurchaseReason(market);
  if (market.mode === "paused") return MODE_LABEL.paused;
  if (anyOffersPurchase(market)) return null;
  return market.no_start || NO_SLOT_REASON;
}

/** What the panel says when nothing is for sale and it has no sentence of the server's to use. */
const NO_SLOT_REASON = "Nothing is for sale right now";

/**
 * The panel's own words for why it offers no purchase control — or `null` when it offers one
 * ({@link offersPurchase}). The paused mode line, the server's no-start sentence for an
 * operator-slot profile with no free window (spec 034 FR-042), or the no-slot sentence's opening:
 * each is the first thing the panel says about it, so "Hire" beside it repeats the panel rather than
 * paraphrasing it.
 */
export function noPurchaseReason(market: Market): string | null {
  if (market.mode === "paused") return MODE_LABEL.paused;
  if (offersPurchase(market)) return null;
  return market.no_start || NO_SLOT_REASON;
}

/**
 * The honest replacement for a purchase control when there is no slot to commit to. An
 * operator-slot profile with no free window says exactly that (FR-042), in the server's words.
 */
function noSlotNote(noStart?: string | null): string {
  if (noStart) {
    return `
    <p class="no-purchase" data-no-slot data-no-start>${esc(noStart)}. The profile stays listed;
      buying opens again when its operators publish a free window.</p>`;
  }
  return `
    <p class="no-purchase" data-no-slot>
      ${NO_SLOT_REASON}: the next slot has no confirmed start and end time yet.
    </p>`;
}

/**
 * The bid/buy form. Server-rendered markup, operated entirely by the plain market script — the
 * submit button ships disabled and the script enables it, because a form that cannot attach its
 * idempotency key must not submit at all. The `<noscript>` says so instead of leaving a dead
 * button unexplained.
 *
 * `checkout` decides which lane the submit takes, and it is written into the markup as
 * `data-checkout-mode` rather than left for the script to infer. Inferring it — "is
 * `window.__everNowCheckout` defined by the time somebody clicks?" — would make the answer depend on
 * script load order and network timing, on the one control in the product that moves money.
 */
/**
 * The total, under the amount box, following it as the buyer types.
 *
 * # The gap this closes
 *
 * On an auctioned seller the amount field was followed by one abstract sentence — *"A 5% buyer fee
 * is added on top of a winning bid"* — and typing into the box changed no text anywhere on the
 * page. The total first appeared AFTER the buyer pressed Place bid and the pay step opened, where
 * the disclosure is excellent and correct (*"Your card is authorised for $73.50 now"*). The idle
 * lane, rendered by this same file, gets it right before the click: *"Price $20.00 · You'll be
 * charged $21.00"*. So the product was inconsistent with itself about when a buyer learns the
 * number, on the two halves of one control.
 *
 * # Why the initial figure is the server's
 *
 * `charged_at_minimum_minor` is `AuctionPolicy::charged_for` applied to the minimum next bid, on
 * the server. That is what makes the FIRST paint correct with no script at all — the same standard
 * the idle lane's `charged_at_floor_minor` already meets. `market.js` then keeps it following the
 * box using `buyer_fee_bps`, which is the rate the engine itself applies rather than a literal.
 *
 * # Rendered only when the server sent both
 *
 * An older payload carrying neither renders NOTHING here, and the fee sentence beside it still
 * states the rule. A plausible-looking total that is not the one the checkout will charge is worse
 * than no total at all — this is the number a buyer decides on.
 */
function chargePreview(market: Market & { mode: "auction" }): string {
  const charged = market.charged_at_minimum_minor;
  const bps = market.buyer_fee_bps;
  if (typeof charged !== "number" || typeof bps !== "number" || bps <= 0) return "";
  return `
      <p class="fee-note" data-charge-preview${feeAttributes(market)}>You'll be charged
        <b class="fact-amount" data-charged data-minor="${charged}" data-currency="${esc(market.currency)}">${esc(moneyMinor(charged, market.currency))}</b>
        if this bid wins (your bid plus the buyer fee).</p>`;
}

function bidForm(
  market: Market,
  minMinor: number,
  label: string,
  readonly: boolean,
  checkout: boolean,
): string {
  const major = minorToMajor(minMinor);
  // The idle lane already prints "You'll be charged" as a fact above the form, from the same
  // server-computed figure — a second copy two inches below it would be the page saying one number
  // twice. Only the lane whose amount can CHANGE needs the total to follow it.
  const preview = market.mode === "auction" ? chargePreview(market) : "";
  return `
    <form class="bid-form" data-bid-form method="post"
      data-seller="${esc(market.seller)}"
      data-currency="${esc(market.currency)}"
      data-min-minor="${minMinor}"
      data-checkout-mode="${checkout ? "element" : "direct"}"
      data-bidder="">
      <label class="bid-amount-label">Amount (${esc(market.currency)}, per this slot)
        <input class="bid-amount" name="amount" inputmode="decimal" autocomplete="off"
          value="${major}"${readonly ? " readonly" : ""} />
      </label>
      ${preview}
      ${checkout ? "" : qualityWarning(market)}
      <button class="bid-submit" type="submit" data-bid-submit disabled>${esc(label)}</button>
      <p class="bid-status" data-bid-status role="status"></p>
      <noscript><p class="bid-noscript fineprint">Bidding needs JavaScript: each bid carries a
      retry-safe key this page generates in your browser. Everything above is exact without it.</p></noscript>
    </form>`;
}

/**
 * D35 §C — the one-liner that goes on the profile page, under the rate.
 *
 * The approved words, verbatim, with the link it names. It sits under the
 * rate because that is where a reader forms a price expectation, and the price is the thing most
 * likely to be read as a quality signal: "a high price on Ever Now means someone was willing to pay
 * it. It does not mean the person is good."
 */
function qualityOneLiner(): string {
  return `
    <p class="quality-note fineprint" data-quality-note>
      Ever Now doesn't vet sellers or guarantee their work.
      <a href="/docs/how-it-works#paid-after-work">What we do and don't guarantee →</a>
    </p>`;
}

/**
 * D35 §B — the short version, above the control that takes the money.
 *
 * # Why this is conditional, and what the condition means
 *
 * In **element** mode the money leaves at the checkout panel's Pay button, and the sentence there
 * is authored by the API (`crates/checkout/src/disclosures.rs::no_quality_warranty`) and written
 * into the disclosure list — server-authored so that no surface, ours or anyone else's client,
 * can drift it. Rendering it here as well would put the identical paragraph twice on one screen,
 * two hundred pixels apart, which reads as a bug and is how a warning starts being scrolled past.
 *
 * In **direct** mode there is no panel: this form's own button is the control that commits, so
 * this is where §B has to be. The ruling is "shown every time, not once" — every time meaning
 * every purchase, above whichever button takes the money.
 *
 * `{duration}` and `{handle}` are filled from real data, per the copy's implementation notes: a
 * disclosure that says "this seller" reads like boilerplate.
 */
function qualityWarning(market: Market): string {
  return `
      <p class="bid-quality fineprint" data-bid-quality>
        You're buying ${esc(purchaseDuration(market))} of ${esc(market.seller)}'s time, not a
        result. Ever Now doesn't vet sellers or guarantee the quality of their work. If they don't
        show up, you get your money back; if you're disappointed, that's between you and them.
        Only buy time from people you've checked out.
      </p>`;
}

/**
 * What is being bought, as a duration reads inside a sentence.
 *
 * `block_nanos` is on the buy-now and paused payloads but NOT on `AuctionMarket`, so the auction
 * lane derives it from the slot it is selling — the same start and end the commitment line above
 * the form already shows the buyer, which is the honest source: it is the block this particular
 * purchase buys, not the seller's current listing, and those two can differ mid-round.
 */
function purchaseDuration(market: Market): string {
  const nanos =
    "block_nanos" in market ? market.block_nanos : (slotNanos(market.slot ?? null) ?? Number.NaN);
  if (!Number.isFinite(nanos)) return "a block";
  const minutes = nanos / 60_000_000_000;
  if (minutes < 60) return `${round(minutes)} minutes`;
  const hours = minutes / 60;
  return hours === 1 ? "1 hour" : `${round(hours)} hours`;
}

/** A slot's length in nanoseconds, or `null` when its timestamps do not parse. */
function slotNanos(slot: Slot | null): number | null {
  if (!slot) return null;
  const start = Date.parse(slot.start);
  const end = Date.parse(slot.end);
  if (Number.isNaN(start) || Number.isNaN(end) || end <= start) return null;
  return (end - start) * 1_000_000;
}

/** Minor units as an editable major-units value: "2550" → "25.50", "2500" → "25". */
function minorToMajor(minor: number): string {
  let digits = String(Math.abs(minor));
  while (digits.length < 3) digits = `0${digits}`;
  const cents = digits.slice(-2);
  const whole = digits.slice(0, -2);
  return cents === "00" ? whole : `${whole}.${cents}`;
}

/**
 * The live auction, on the seller's own page — the surface where a buyer commits money.
 *
 * # The disclosure says WHY, not which ruling
 *
 * It does not end `…is a sniping window (spec 003 US4.2).`, on a public page, above the button
 * that takes the money. To the person reading it that parenthesis resolves to nothing at all, so a
 * sentence built to earn trust would spend its last four words proving it was
 * written for somebody else. The reason is now stated in the reader's terms and the citation lives
 * here, in the comment, which is where the rest of this repo keeps them — spec 003 US4.2 is the
 * requirement, and `tools/check-reader-copy.mjs` is the gate that keeps it on this side of the
 * line.
 *
 * # The refund was the missing half of the fee note
 *
 * The panel disclosed the hard cap and the buyer fee and said nothing about what happens to the
 * money of a bidder who loses — which is the single thing that separates this from a penny
 * auction, and the thing D1/C1 rules must be said: *"every bid that is beaten is returned in full,
 * automatically."* `/pricing` said it; the page where the money is actually committed did not.
 *
 * It did exist server-side, in the checkout sheet's disclosures — but only AFTER the buyer clicks
 * Place bid and an intent is prepared, and under the direct (non-checkout) posture that sheet
 * never opens at all. A promise a buyer can only read after committing is not a promise they can
 * act on. This is the pre-commitment statement; the sheet's lane-specific sentence stays where it
 * is.
 */
/**
 * The RULE under "Minimum next bid" — the step, not just this step's value (D80).
 *
 * # Why a bare number was not enough
 *
 * The panel stated `Minimum next bid $37.37` and stopped. A bidder could see what their own bid
 * had to reach and had no way at all to work out what the bid after theirs would cost — which is
 * the whole shape of the decision they are making in an ascending auction. `/pricing` and `/sell`
 * both carry the rule in prose; the page where the money is actually committed did not, so the
 * one reader who needed it was the one reader who could not get it.
 *
 * # It is stated from the policy, never restated as a literal
 *
 * Both numbers come off the market payload, which reads them from `AuctionPolicy` — the same
 * struct `minimum_to_displace` applies. D80 is configuration ("reversing or tuning it is a value
 * change and a new ruling, not a rebuild"), and a ruling copied into a page is a ruling that will
 * one day be two numbers. `/docs/how-it-works` makes exactly this promise about its own figures.
 *
 * # Absent rather than invented
 *
 * An older payload carrying neither field renders NOTHING, not a default: a bid ladder is the one
 * thing on this page a reader will act on arithmetically, and a plausible-looking rule that is not
 * the one the engine applies is worse than no rule at all. The minimum above is server-computed
 * and stays correct either way.
 *
 * The rate is basis points on the wire (see `AuctionMarket`), so the percentage is integer
 * division here and can never render as `5.000000000000001%`.
 */
function incrementRule(market: Market & { mode: "auction" }): string {
  const bps = market.increment_rate_bps;
  const floor = market.increment_floor_minor;
  if (typeof bps !== "number" || typeof floor !== "number" || bps <= 0 || floor <= 0) return "";
  // Whole percents render as "5%"; a rate later moved to 7.5% renders as "7.5%".
  const whole = Math.trunc(bps / 100);
  const fraction = bps % 100;
  const rate = fraction === 0 ? `${whole}` : `${whole}.${String(fraction).padStart(2, "0")}`;
  return `
    <p class="fee-note fineprint" data-increment-rule>
      Each bid has to beat the standing one by ${esc(rate)}% or
      ${esc(moneyMinor(floor, market.currency))}, whichever is larger.
    </p>`;
}

/**
 * The buyer-fee rule, in the panel's own prose — the RATE, beside the total the form now shows.
 *
 * It said "A 5% buyer fee is added on top of a winning bid" as a literal, which was true and was
 * the only thing this panel ever said about the charge: no number followed the amount box, so a
 * bidder had to do the arithmetic themselves and then trust it. Both halves belong here — the rule
 * for someone reading the page, and the total for someone about to commit — and the rate is read
 * off the payload for the reason `incrementRule` reads its own: a ruled percentage copied into a
 * client is a percentage that will one day be two numbers.
 *
 * The literal survives as the fallback for a payload with no rate on it, because a panel that
 * silently stopped mentioning the fee would be worse than one quoting a stale figure.
 */
/** The fee fields every selling payload carries, auction-family or fixed-price. */
type FeeFields = {
  readonly currency: string;
  readonly buyer_fee_bps?: number;
  readonly buyer_fee?: FeeBand;
};

function buyerFeeSentence(market: FeeFields): string {
  const band = feeBand(market);
  return `A ${esc(percentLabel(band.starter_bps))}% buyer fee is added on top of a winning bid,
      ${esc(percentLabel(band.pro_bps))}% on what you buy above
      ${esc(moneyMinor(band.threshold_minor, market.currency).replace(/\.00$/, ""))} in a calendar month.`;
}

/** The buyer schedule a payload carries: its band, or D115's with the payload's own Starter rate. */
function feeBand(market: FeeFields) {
  const bps = market.buyer_fee_bps;
  return (
    market.buyer_fee ?? {
      ...D115_BUYER,
      starter_bps: typeof bps === "number" && bps > 0 ? bps : D115_BUYER.starter_bps,
    }
  );
}

/**
 * The fee schedule on a node whose figure `market.js` keeps exact: the Starter rate (what the
 * server's figure was priced at, for a buyer new this month) and the rest of D115's band, so a
 * signed-in buyer's own month (`GET /v1/my/fees`) can re-price it. Empty for a payload without a
 * rate, which leaves the server's figure alone.
 */
function feeAttributes(market: FeeFields): string {
  const bps = market.buyer_fee_bps;
  if (typeof bps !== "number" || bps <= 0) return "";
  const band = feeBand(market);
  return ` data-fee-bps="${band.starter_bps}" data-fee-pro-bps="${band.pro_bps}" data-fee-threshold="${band.threshold_minor}"`;
}

/**
 * The seller's standard price for this block, under the lower amount a buyer can have it for
 * (spec 049). Empty when the seller states none, or bidding has passed it.
 *
 * The saving is printed only for an idle seller, whose slot sells at exactly this amount to the first
 * buyer. In a round the amount moves with every bid, and a percentage beside it would go stale.
 */
function standardPriceFact(market: Market, askMinor: number): string {
  const standard = standardPrice(market.standard_price_minor, askMinor);
  if (standard === null) return "";
  const exact = market.mode !== "auction" && standard.percentUnder > 0;
  const saving = exact
    ? ` <span class="offer-discount">(${standard.percentUnder}% off)</span>`
    : "";
  return `
      <div class="fact"><dt>Standard price</dt>
        <dd data-standard-price data-minor="${standard.minor}">${esc(moneyMinor(standard.minor, market.currency))}${saving}</dd></div>`;
}

function auctionSection(market: Market & { mode: "auction" }): string {
  const leader =
    typeof market.leader_amount_minor === "number"
      ? moneyMinor(market.leader_amount_minor, market.currency)
      : "No bids yet";
  return `
    <dl class="market-facts">
      <div class="fact"><dt>Current leader</dt>
        <dd class="fact-amount" data-leader${
          typeof market.leader_amount_minor === "number"
            ? ` data-minor="${market.leader_amount_minor}"`
            : ""
        } data-currency="${esc(market.currency)}">${esc(leader)}</dd></div>
      <div class="fact"><dt>Minimum next bid</dt>
        <dd class="fact-amount" data-min-bid data-minor="${market.minimum_next_bid_minor}" data-currency="${esc(market.currency)}">${esc(moneyMinor(market.minimum_next_bid_minor, market.currency))}</dd></div>${standardPriceFact(market, market.minimum_next_bid_minor)}
      <div class="fact"><dt>Bidding closes</dt>
        <dd data-close data-at="${esc(market.scheduled_close)}">${esc(utcStamp(market.scheduled_close))}</dd></div>
      <div class="fact"><dt>No later than</dt>
        <dd data-cap data-at="${esc(market.hard_cap)}">${esc(utcStamp(market.hard_cap))}</dd></div>
    </dl>${incrementRule(market)}
    <p class="fee-note fineprint">A bid in the last moments pushes the close back a little, but
      never past the hard stop above. If you are outbid, your money comes back in full,
      automatically.
      ${buyerFeeSentence(market)}</p>`;
}

function buyNowSection(market: Market & { mode: "buy_now" | "paused" }): string {
  const standard = standardPrice(market.standard_price_minor, market.floor_minor);
  const priceLabel = standard === null ? "Price" : "Minimum bid";
  return `
    <dl class="market-facts">
      <div class="fact"><dt>${priceLabel}</dt>
        <dd class="fact-amount" data-floor data-minor="${market.floor_minor}" data-currency="${esc(market.currency)}">${esc(moneyMinor(market.floor_minor, market.currency))}</dd></div>${standardPriceFact(market, market.floor_minor)}
      <div class="fact"><dt>You'll be charged</dt>
        <dd class="fact-amount" data-charged data-minor="${market.charged_at_floor_minor}" data-price-minor="${market.floor_minor}" data-currency="${esc(market.currency)}"${feeAttributes(market)}>${esc(moneyMinor(market.charged_at_floor_minor, market.currency))}</dd></div>
      <div class="fact"><dt>Block</dt>
        <dd>${esc(blockLabel(market.block_nanos))}</dd></div>
    </dl>
    <p class="fee-note fineprint">Includes the buyer fee, so this is what leaves your card.
      ${buyerFeeSentence(market).replace("on top of a winning bid", "on top of the price")}
      The first buyer to pay wins the slot.</p>`;
}

// ── Fixed price (spec 037) ────────────────────────────────────────────────────────────────────

/** "10 hours" for an hour block; "One 1-hour block" (the listing's own block) for the one-block offer. */
function offerLabel(offer: FixedOffer, blockNanos: number): string {
  if (offer.hours != null) return offer.hours === 1 ? "1 hour" : `${offer.hours} hours`;
  return `One ${blockLabel(blockNanos)}`;
}

/** The facts above the offers: the list price per hour and the block it is sold in. */
function fixedFacts(market: FixedPriceMarket): string {
  const rate =
    market.list_price_minor == null
      ? "No price set yet"
      : `${moneyMinor(market.list_price_minor, market.currency)}/h`;
  return `
    <dl class="market-facts">
      <div class="fact"><dt>Price</dt>
        <dd class="fact-amount" data-list-price${market.list_price_minor == null ? "" : ` data-minor="${market.list_price_minor}"`} data-currency="${esc(market.currency)}">${esc(rate)}</dd></div>
      <div class="fact"><dt>Block</dt>
        <dd>${esc(blockLabel(market.block_nanos))}</dd></div>
    </dl>`;
}

/** The badge and sentence for how a team's price is meant (FR-021), when the listing says. */
function billingBadge(market: FixedPriceMarket): string {
  const billing = market.billing;
  if (!billing?.badge) return "";
  return `
    <p class="billing-badge" data-billing="${esc(billing.mode)}">
      <span class="billing-badge-label">${esc(billing.badge)}</span>${billing.sentence ? ` ${esc(billing.sentence)}` : ""}
    </p>`;
}

/**
 * One offer: what it is, its price, what leaves the card, when it starts, then — only when it can
 * be bought — "Take it now". The start is printed before the button, as on every purchase control
 * (D36). A greyed offer carries the server's reason and no button.
 */
function offerRow(
  market: FixedPriceMarket,
  offer: FixedOffer,
  checkout: boolean,
  selling: boolean,
): string {
  const label = offerLabel(offer, market.block_nanos);
  const discount =
    offer.discount_bps > 0
      ? ` <span class="offer-discount">${esc(percentLabel(offer.discount_bps))}% off</span>`
      : "";
  const open = buyable(market, offer);
  const facts = `
        <p class="offer-price"><span class="offer-name">${esc(label)}</span>${discount}
          <b class="fact-amount" data-offer-price data-minor="${offer.price_minor}" data-currency="${esc(offer.currency)}">${esc(moneyMinor(offer.price_minor, offer.currency))}</b></p>
        <p class="offer-charged fineprint">You'll be charged
          <b data-offer-charged data-minor="${offer.charged_at_price_minor}" data-price-minor="${offer.price_minor}" data-currency="${esc(offer.currency)}"${feeAttributes(market)}>${esc(moneyMinor(offer.charged_at_price_minor, offer.currency))}</b>
          (the price plus the buyer fee).</p>`;
  if (!open) {
    const reason =
      offer.reason || (selling ? market.no_start || NO_SLOT_REASON : "not selling right now");
    return `
      <li class="offer offer-unavailable" data-offer="${esc(offer.offer)}" aria-disabled="true">${facts}
        <p class="offer-why">${esc(reason.charAt(0).toUpperCase() + reason.slice(1))}</p>
      </li>`;
  }
  return `
      <li class="offer" data-offer="${esc(offer.offer)}">${facts}
        ${slotCommitment(offer.slot, market.starts_kind)}
        <form class="bid-form purchase-form" data-purchase-form method="post"
          data-seller="${esc(market.seller)}"
          data-offer="${esc(offer.offer)}"
          data-currency="${esc(offer.currency)}"
          data-total-minor="${offer.charged_at_price_minor}"
          data-checkout-mode="${checkout ? "element" : "direct"}">
          <button class="bid-submit purchase-submit" type="submit" data-purchase-submit disabled>Take it now</button>
          <p class="bid-status purchase-status" data-purchase-status role="status"></p>
        </form>
      </li>`;
}

/** The fixed-price panel's sections, in the order the auction panel keeps: facts, offers, sheet. */
function fixedSections(market: FixedPriceMarket, checkout: CheckoutPanel | null): string[] {
  const sections: string[] = [fixedFacts(market), billingBadge(market)];
  if (market.escrow) sections.push(ESCROW_NOTE);
  const selling = market.mode === "fixed_price";
  if (market.offers.length === 0) {
    sections.push(noSlotNote(market.no_start));
    return sections;
  }
  const rows = market.offers.map((offer) => offerRow(market, offer, checkout !== null, selling));
  sections.push(`
    <ul class="offers" data-offers>${rows.join("")}
    </ul>
    <p class="fee-note fineprint">Each total includes the buyer fee, so it is what leaves your card.
      ${buyerFeeSentence(market).replace("on top of a winning bid", "on top of the price")}</p>`);
  if (market.block_is_what_you_bought) {
    sections.push(`
    <p class="block-note fineprint" data-block-note>${esc(market.block_is_what_you_bought)}</p>`);
  }
  if (selling && market.offers.some((offer) => buyable(market, offer))) {
    sections.push(`
    <noscript><p class="bid-noscript fineprint">Taking an offer needs JavaScript: each purchase
    carries a retry-safe key this page generates in your browser. Everything above is exact
    without it.</p></noscript>`);
    // Hidden until "Take it now" opens it, like the bid sheet.
    if (checkout) sections.push(renderCheckout({ ...checkout, kind: "purchase" }));
  }
  if (market.mode === "paused") {
    sections.push(`
    <p class="paused-note" data-paused>
      This seller has paused selling. When they return, the offers above are on sale again at the
      same prices.
    </p>`);
  }
  return sections;
}

/**
 * What the market panel needs to know beyond the market itself.
 *
 * Both knobs exist because whichever of the two blocks on this page is present carries the
 * seller's identity. When the identity card renders above, it carries the name and the badge;
 * when the seller wrote no card — the entire seeded corpus, and every seller in their first hour —
 * the card is not there and the market panel, the block that is always present, has to say who
 * this is and what they are.
 */
export type MarketRenderOptions = {
  /**
   * Whether this panel opens with the page's `<h1>`: the seller's `@handle`.
   *
   * `false` when an identity card stands above it — the card's name is then the page's one `h1`
   * and its `@handle` the one place the address is printed, and the panel opens with its block
   * heading, "Buy time", like every other block on the page. The handle twice — `@maya-chen` on
   * the card and `maya-chen` as the panel's heading — was the defect.
   *
   * Defaults to `true`, so a caller that forgets it still leaves the page a heading.
   */
  readonly pageHeading?: boolean;
  /**
   * Whether this panel prints the VISIBLE kind badge.
   *
   * `false` when an identity card stands above it and has already said so — two pills two inches
   * apart is the page saying one fact twice. The machine-readable `data-kind` attribute is
   * emitted either way, because a scraper reads the market block whether or not a human would
   * have seen the card.
   *
   * Defaults to `true`: a caller that forgets this argument discloses too much rather than too
   * little, which is the only safe direction for a disclosure.
   */
  readonly discloseKind?: boolean;
  /** Markup printed under the handle when no identity card above the panel carries it. */
  readonly underHeading?: string;
  /**
   * Whether a session stands behind this request. Only the boolean reaches the markup: with it,
   * `market.js` asks `GET /v1/my/fees` for the buyer's own month and re-prices "You'll be charged"
   * at their actual D115 tier. The figure itself never enters the server-rendered page.
   */
  readonly signedIn?: boolean;
};

/** Human labels for the mode line. */
const MODE_LABEL: Record<Market["mode"], string> = {
  buy_now: "Available now: first buyer at the price wins",
  auction: "Live auction on the next slot",
  paused: "Not selling right now",
};

/** The mode line of a fixed-price listing. */
const FIXED_MODE_LABEL: Record<FixedPriceMarket["mode"], string> = {
  fixed_price: "Fixed price: take an offer at the seller's price",
  paused: "Not selling right now",
};

// When the money is held until the slot has happened, SAY SO on the page a person reads.
//
// The markdown twin has carried this line for as long as the tier has existed ("Paid after
// work: money is released only after the slot happened") and the HTML said nothing, because
// `~/server/market` never declared the `escrow` field the API has always sent — so no typed
// renderer could see it. A buyer on the page could not learn, before paying, that their money
// would not reach the seller until the time was delivered; the agent reading the .md could.
//
// Rendered only when the field says `true`. An absent field is silence, never "no escrow": a
// disclosure invented from a missing value is worse than one omitted.
const ESCROW_NOTE = `
    <p class="escrow-note fineprint" data-escrow-note>
      Paid after work: your money is held and released to the seller only after the slot has
      happened. <a href="/docs/how-it-works#paid-after-work">How this works →</a>
    </p>`;

/** The auction family's sections (`auction`, `buy_now`, `paused`): facts, slot, control, sheet. */
function auctionFamilySections(market: Market, checkout: CheckoutPanel | null): string[] {
  const sections: string[] = [];

  if (market.mode === "auction") {
    sections.push(auctionSection(market));
    // A pause the seller has already asked for, on the round it cannot stop (D43 rule 1,
    // review A7). The bid form stays — this round is real, the money committed to it is real,
    // and refusing bids here would be the pause cancelling a commitment, which is the one thing
    // the ruling forbids. What the page adds is the sentence: a bidder who wins this slot should
    // know there will not be another one soon, and the seller who pressed the button should see
    // that it did something.
    if (market.paused) {
      sections.push(`
    <p class="paused-note" data-paused-pending>
      This seller has paused selling. The auction below still runs and the winning bid stands:
      pausing takes effect when the current auction closes, and no new slot opens after it.
    </p>`);
    }
  } else {
    sections.push(buyNowSection(market));
  }
  if (market.escrow) sections.push(ESCROW_NOTE);

  if (market.mode === "paused") {
    // A paused seller runs no auction and sells nothing (D43). No slot promise is shown either:
    // rendering a datetime nobody can buy reads as a listing, and a listing it is not.
    sections.push(`
    <p class="paused-note" data-paused>
      This seller has paused selling. When they return, the next slot opens at the price above
      (a pause never resets the floor).
    </p>`);
  } else if (offersPurchase(market)) {
    sections.push(slotCommitment(market.slot, market.starts_kind));
    if (market.mode === "auction") {
      sections.push(
        bidForm(market, market.minimum_next_bid_minor, "Place bid", false, checkout !== null),
      );
    } else {
      // "Take it now", never "Buy now". The lexicon in docs/product/vocabulary.md names this
      // exact control — *instant purchase, no competition* → **take it now**, with "buy now" in
      // the banned column — and the earlier copy pass
      // reached the prose on /pricing ("a request at or above their floor takes it now") and
      // missed the button, which is the one string a buyer actually reads before paying.
      // `shell/copy.test.ts` now bans the phrase here so it cannot come back.
      sections.push(bidForm(market, market.floor_minor, "Take it now", true, checkout !== null));
    }
    // Hidden until "Place bid" opens it: a card box sitting open under every seller page would
    // ask for a card from everyone who came to read a profile.
    if (checkout) sections.push(renderCheckout(checkout));
  } else {
    // D36: no concrete datetime, no purchase control. This branch existing — and being reachable
    // from a fixture — is what the absence test with its control pins down.
    sections.push(noSlotNote(market.no_start));
  }
  return sections;
}

/**
 * The page body for one seller's market, as HTML.
 *
 * Ordering inside the live region is fixed and load-bearing: facts, then the slot commitment,
 * then — only when the commitment exists — the purchase control. The market script patches values
 * into this markup by `data-` selector and never restructures it.
 *
 * `checkout` is the payment sheet this deployment takes money through, or `null` when it takes
 * money the direct way (the fake rail, and every existing e2e run). It rides **inside** the
 * purchase-control branch rather than beside it, which is what keeps D36 mechanical: a market
 * with no concrete slot datetime renders no bid form, and therefore no card box either — the
 * sheet cannot outlive the rule that gates the button which opens it.
 */
export function renderMarket(
  market: AnyMarket,
  checkout: CheckoutPanel | null = null,
  options: MarketRenderOptions = {},
): string {
  const sections = isFixedPrice(market)
    ? fixedSections(market, checkout)
    : auctionFamilySections(market, checkout);

  // D35 §C, under the rate on every mode, because the rate is shown on every mode and the ruling
  // puts the one-liner under it. This is the disclosure that is always visible; §B is the fuller
  // one at the moment of purchase. Fine print at the foot of the block (less bold, smaller, at the
  // bottom): under the rate and on the page in every mode, without being the loudest sentence
  // between the price and the button.
  sections.push(qualityOneLiner());

  // **What the seller IS, on the block that is always on the page (D54, D62).**
  //
  // `data-kind` is emitted whenever the kind resolves, card or no card: it is the machine-readable
  // disclosure, the attribute a test, a crawler or an agent buyer reads instead of a pill. The
  // visible pill is suppressed only when the identity card above has already shown one
  // (`discloseKind: false`) — never because the kind is inconvenient to render.
  //
  // Unresolved emits neither. A seller nobody has described gets silence, because the alternative
  // — a "Human" pill on a page that has no idea — is the defect this code exists to prevent.
  const kind = sellerKind({ profile: null, market });
  const kindAttribute = kind ? ` data-kind="${esc(kind)}"` : "";
  const kindBadge =
    kind && options.discloseKind !== false
      ? ` <span class="profile-kind profile-kind-${esc(kind)}">${esc(KIND_BADGE[kind])}</span>`
      : "";
  // The page's h1 with no card above — the handle, written as an address the way the card and the
  // held-handle page write it — or, under a card, this block's own heading. `market-title` is the
  // id the route's wrapper names its section by.
  const heading =
    options.pageHeading === false
      ? `<h2 class="market-title" id="market-title">Buy time</h2>`
      : `<h1 class="market-handle">@${esc(market.seller)}</h1>`;

  return `
  <div class="market" data-market data-mode="${market.mode}"${isFixedPrice(market) ? ` data-listing-mode="fixed_price"` : ""}${kindAttribute}${options.signedIn ? " data-signed-in" : ""}
    data-seller="${esc(market.seller)}"
    data-live-topics="seller/${esc(market.seller)}">
    <header class="market-head">
      ${heading}
      <p class="market-mode">${isFixedPrice(market) ? FIXED_MODE_LABEL[market.mode] : MODE_LABEL[market.mode]}${kindBadge}</p>
      ${options.pageHeading === false ? "" : (options.underHeading ?? "")}
    </header>
    <div class="market-live">${sections.join("\n")}
    </div>
  </div>`;
}

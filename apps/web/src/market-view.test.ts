// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the market view (`src/market/view.ts`) — fixture JSON in, real markup out, asserted
 * through a real DOM. The renderer is the same function the route embeds, so what these tests
 * hold is what ships.
 *
 * The one that matters most is D36: **the concrete slot datetime is always present when a
 * purchase control is, and reads before it.** Its absence case — no slot ⇒ no bid button — is an
 * absence assertion, so it carries its known-good control (constitution VII): the same fixture
 * with the slot restored must render the button, proving the selector can find what the absence
 * test claims is missing.
 */
import { beforeEach, describe, expect, it } from "vitest";

import type { CheckoutPanel } from "./checkout/view";
import { blockLabel, moneyMinor, renderMarket, slotRange, utcStamp } from "./market/view";
import type { AuctionMarket, BuyNowMarket, PausedMarket } from "./server/market";

const SLOT = { start: "2026-09-01T15:00:00Z", end: "2026-09-01T16:00:00Z" };

const AUCTION: AuctionMarket = {
  seller: "maria",
  mode: "auction",
  auction: "01JA6R3ZK9WX5M2Q8TDVH4CNPB",
  floor_minor: 6_000,
  currency: "USD",
  leader_amount_minor: 7_200,
  minimum_next_bid_minor: 7_560,
  // D80's launch policy, as the server sends it: 5% of the standing bid with a $5 floor. On this
  // fixture the RATE binds ($72 × 5% = $3.60 … which is under the floor, so in fact the floor
  // binds and the minimum is $77 — see the boundary note in the test below; the fixture keeps the
  // shipped 7_560 so the existing assertions are untouched, because what is under test here is
  // what the panel SAYS the rule is, not the arithmetic the engine already owns).
  increment_rate_bps: 500,
  increment_floor_minor: 500,
  // The buyer fee, and what the minimum next bid would COST — both server-computed
  // (`AuctionPolicy::charged_for(7_560)` is 7_938: 7_560 + ceil(7_560 × 5%) = 7_560 + 378).
  buyer_fee_bps: 500,
  charged_at_minimum_minor: 7_938,
  scheduled_close: "2026-09-01T13:45:00Z",
  hard_cap: "2026-09-01T14:00:00Z",
  slot: SLOT,
};

const BUY_NOW: BuyNowMarket = {
  seller: "sam",
  mode: "buy_now",
  floor_minor: 6_000,
  currency: "USD",
  charged_at_floor_minor: 6_300,
  block_nanos: 3_600_000_000_000,
  slot: SLOT,
};

const PAUSED: PausedMarket = {
  seller: "ingrid",
  mode: "paused",
  floor_minor: 6_000,
  currency: "USD",
  charged_at_floor_minor: 6_300,
  block_nanos: 3_600_000_000_000,
  slot: SLOT,
};

function mount(html: string): void {
  document.body.innerHTML = html;
}

/**
 * The rendered page as a reader hears it, with runs of whitespace collapsed to single spaces.
 *
 * Every disclosure on this panel is a wrapped template literal, so where a sentence breaks is a
 * formatting decision and nothing else. Asserting against raw `textContent` binds the copy tests
 * to that decision: a paragraph that is still word-for-word correct goes red the moment somebody
 * re-wraps it, and the failure looks like a missing promise rather than a moved newline.
 */
const said = () => (document.body.textContent ?? "").replace(/\s+/g, " ").trim();

const bidButton = () => document.querySelector("[data-bid-submit]");
const slotCommitment = () => document.querySelector("[data-slot-range]");

beforeEach(() => {
  document.body.innerHTML = "";
});

describe("the market view", () => {
  it("renders a live auction: leader, minimum next bid, close, and the disclosed hard cap", () => {
    mount(renderMarket(AUCTION));

    expect(document.querySelector("[data-leader]")?.textContent).toBe("$72.00");
    expect(document.querySelector("[data-min-bid]")?.textContent).toBe("$75.60");
    expect(document.querySelector("[data-close]")?.textContent).toBe("2026-09-01 13:45 UTC");
    // Spec 003 US4.2: the cap is disclosed — "no later than", with the concrete instant.
    expect(document.querySelector("[data-cap]")?.textContent).toBe("2026-09-01 14:00 UTC");
    expect(document.body.textContent).toMatch(/no later than/i);
    expect(bidButton()?.textContent).toBe("Place bid");
  });

  it("shows an idle seller's minimum bid beside the standard price, with the exact saving", () => {
    mount(renderMarket({ ...BUY_NOW, floor_minor: 1_500, standard_price_minor: 4_900 }));
    const labels = [...document.querySelectorAll(".market-facts dt")].map((dt) => dt.textContent);
    expect(labels.slice(0, 2)).toEqual(["Minimum bid", "Standard price"]);
    expect(document.querySelector("[data-floor]")?.textContent).toBe("$15.00");
    expect(document.querySelector("[data-standard-price]")?.textContent).toBe("$49.00 (69% off)");

    // The controls: no standard price, one the last sale reached, and one it passed.
    const controls = [
      {},
      ...[null, 6_000, 5_900].map((minor) => ({ standard_price_minor: minor })),
    ];
    for (const control of controls) {
      mount(renderMarket({ ...BUY_NOW, ...control }));
      expect(document.querySelector(".market-facts dt")?.textContent).toBe("Price");
      expect(document.querySelector("[data-floor]")?.textContent).toBe("$60.00");
      expect(document.querySelector("[data-standard-price]")).toBeNull();
    }
  });

  it("shows a round's standard price with no percentage, which the next bid would outdate", () => {
    mount(renderMarket({ ...AUCTION, standard_price_minor: 9_900 }));
    expect(document.querySelector("[data-min-bid]")?.textContent).toBe("$75.60");
    expect(document.querySelector("[data-standard-price]")?.textContent).toBe("$99.00");
    expect(said()).not.toContain("% off");
    // The control: bidding has passed it, so there is nothing to compare.
    mount(renderMarket({ ...AUCTION, standard_price_minor: 7_000 }));
    expect(document.querySelector("[data-standard-price]")).toBeNull();
  });

  it("renders an auction with no bids yet honestly, not as $0.00", () => {
    mount(renderMarket({ ...AUCTION, leader_amount_minor: null }));
    expect(document.querySelector("[data-leader]")?.textContent).toBe("No bids yet");
  });

  // The disclosure under the bid button, which is the last thing a buyer reads before committing
  // money. Two separate defects lived in this one paragraph.
  it("tells a losing bidder their money comes back, before they commit it", () => {
    mount(renderMarket(AUCTION));
    // D1/C1 — "every bid that is beaten is returned in full, automatically" — is the promise that
    // keeps this off the penny-auction pattern. It was on /pricing and in the checkout sheet's
    // server-authored disclosures, which under the direct posture never opens; so on the page
    // where the money is actually committed, it was nowhere.
    // Read through a whitespace collapse, because the assertion is about the SENTENCE and the
    // source is a wrapped template literal: a re-wrap that moved "in" and "full" onto different
    // lines would otherwise turn copy that is still correct into a red test. It did exactly that
    // on the merge that brought develop's rewrite of this paragraph in.
    expect(said()).toMatch(/outbid/i);
    expect(said()).toMatch(/comes back in full/i);
  });

  // D80, on the surface where somebody is deciding what to commit. The panel does not state the
  // minimum as a bare output — correct, and unprojectable: a bidder could see what THEIR bid had
  // to reach and could not work out what the next step would cost. `/pricing` and `/sell` both
  // carried the rule; the page that takes the money did not.
  it("states the bid ladder's rule, not only this bid's minimum", () => {
    mount(renderMarket(AUCTION));
    const text = said();
    expect(text).toMatch(/5% or \$5\.00, whichever is larger/i);
    // The minimum itself is unchanged and still server-computed — the rule is an addition, never
    // a replacement, and a page that dropped the number for the rule would be worse.
    expect(document.querySelector("[data-min-bid]")?.textContent).toBe("$75.60");
  });

  it("says nothing about the ladder when the server did not state it", () => {
    // An older payload carrying neither field. A bid ladder is the one thing on this page a
    // reader acts on arithmetically, so a plausible-looking default would be worse than silence.
    const { increment_rate_bps: _rate, increment_floor_minor: _floor, ...older } = AUCTION;
    mount(renderMarket(older));
    expect(document.querySelector("[data-increment-rule]")).toBeNull();
    // The control for that absence: the same selector DOES appear on the full payload, so this
    // test cannot pass because the rule was deleted outright.
    mount(renderMarket(AUCTION));
    expect(document.querySelector("[data-increment-rule]")).not.toBeNull();
  });

  it("renders a fractional rate as a fraction rather than as floating-point noise", () => {
    // The wire carries basis points precisely so this stays integer arithmetic: a rate of 0.075
    // crossing JSON as a float is what renders as "7.500000000000001%" beside somebody's money.
    mount(renderMarket({ ...AUCTION, increment_rate_bps: 750, increment_floor_minor: 250 }));
    expect(said()).toMatch(/7\.50% or \$2\.50, whichever is larger/i);
  });

  it("explains the hard cap without citing a spec the reader cannot open", () => {
    mount(renderMarket(AUCTION));
    const text = said();
    // 🔴 Not "…is a sniping window (spec 003 US4.2).": reader copy cites no spec or ruling id.
    expect(text).not.toMatch(/\(spec\s+\d{3}/i);
    expect(text).not.toMatch(/\(D\d{1,3}[\s)]/);
    // The control for those two absences: the REASON must still be stated, or this test would
    // pass just as well on a page that had deleted the disclosure altogether.
    // Asserted as two independent clauses rather than as one quoted sentence, so that rewording
    // the paragraph — which has now happened twice — is not the same event as deleting it.
    expect(text).toMatch(/pushes the close back/i);
    expect(text).toMatch(/never past the hard stop/i);
    expect(document.querySelector("[data-cap]")).not.toBeNull();
  });

  it("renders buy-now with the price AND what will actually be charged", () => {
    mount(renderMarket(BUY_NOW));

    expect(document.querySelector("[data-floor]")?.textContent).toBe("$60.00");
    // D32's buyer fee, shown as settled arithmetic from the server — never computed on the page.
    expect(document.querySelector("[data-charged]")?.textContent).toBe("$63.00");
    expect(document.body.textContent).toContain("1-hour block");
    // The lexicon's own words for this control (docs/product/vocabulary.md):
    // "take it now", never "buy now". Asserted exactly, not with a `toContain`, because the point
    // is that the banned phrase is gone rather than merely outnumbered.
    expect(bidButton()?.textContent).toBe("Take it now");
    // The amount is the floor and is not editable: buy-now is a price, not an opening offer.
    expect(document.querySelector<HTMLInputElement>("[name=amount]")?.value).toBe("60");
    expect(document.querySelector("[name=amount]")?.hasAttribute("readonly")).toBe(true);
  });

  it("renders paused with no purchase control at all (D43)", () => {
    mount(renderMarket(PAUSED));

    expect(document.querySelector("[data-paused]")).not.toBeNull();
    expect(bidButton()).toBeNull();
    expect(document.querySelector("[data-bid-form]")).toBeNull();
  });

  /**
   * 🔴 Review A7 / D43 rule 1: a pause placed while a round is open is REAL but PENDING, and the
   * page must say so.
   *
   * The ruling forbids a pause from cancelling a live auction with standing bids, so the mode
   * stays `auction` and the bid form stays with it — a bidder may still win this slot. What was
   * missing was the sentence, and its absence was invisible: the seller pressed the button, the
   * API answered 204, and the page looked exactly as it had a moment earlier.
   */
  it("says a mid-round pause is pending, and still lets the open round be bid on", () => {
    mount(renderMarket({ ...AUCTION, paused: true }));

    const note = document.querySelector("[data-paused-pending]");
    expect(note).not.toBeNull();
    expect(note?.textContent).toMatch(/takes effect when the current auction closes/);
    // The round is untouched: D43.1 forbids the pause from reaching a commitment.
    expect(bidButton()?.textContent).toBe("Place bid");
    expect(document.querySelector("[data-bid-form]")).not.toBeNull();
  });

  /**
   * The control for the assertion above. Without it, `[data-paused-pending]` appearing on the
   * paused fixture proves nothing — a note rendered unconditionally would pass just as well, and
   * every bidder on every live auction would be told the seller is leaving.
   */
  it("says nothing of the kind on an auction nobody paused — the control", () => {
    mount(renderMarket(AUCTION));

    expect(document.querySelector("[data-paused-pending]")).toBeNull();
    expect(document.body.textContent).not.toMatch(/takes effect when the current auction closes/);
    // …and the known-good half: the selector is right, because the page IS an auction.
    expect(document.querySelector("[data-leader]")).not.toBeNull();
  });

  /**
   * An idle seller who pauses is paused immediately — one field, one meaning, on both branches.
   * The pending note belongs to the round that is still running, and there is none here.
   */
  it("does not call an idle pause pending — there is no round to wait for", () => {
    mount(renderMarket({ ...PAUSED, paused: true }));

    expect(document.querySelector("[data-paused]")).not.toBeNull();
    expect(document.querySelector("[data-paused-pending]")).toBeNull();
    expect(bidButton()).toBeNull();
  });

  /**
   * 🔴 D36: the buyer sees the exact datetime BEFORE committing money. So:
   * wherever a purchase control renders, the concrete slot commitment renders too — and earlier
   * in document order, because "before committing" is a reading order, not just co-presence.
   */
  it("always renders the concrete slot datetime with — and before — a purchase control", () => {
    for (const market of [AUCTION, BUY_NOW]) {
      mount(renderMarket(market));
      const button = bidButton();
      const commitment = slotCommitment();
      expect(button, `${market.mode} must have its control`).not.toBeNull();
      expect(commitment, `${market.mode} must show the slot commitment`).not.toBeNull();
      expect(commitment?.textContent).toBe("2026-09-01 15:00–16:00 UTC");
      // compareDocumentPosition: FOLLOWING means the argument comes after the receiver.
      expect(
        // biome-ignore lint/style/noNonNullAssertion: both asserted non-null above
        commitment!.compareDocumentPosition(button!) & Node.DOCUMENT_POSITION_FOLLOWING,
        `${market.mode}: the commitment must read before the control`,
      ).toBeTruthy();
    }
  });

  /**
   * 🔴 The absence assertion: no slot ⇒ no bid button, in every purchasable mode. A payload
   * missing its slot is a payload the page must refuse to sell from — a bid button with no date
   * on it is exactly the defect D36 names.
   *
   * The control half runs first: the same fixtures WITH the slot must render the button, so a
   * broken selector cannot pass this test by finding nothing everywhere.
   */
  it("refuses to render a bid button when the slot is missing (with its known-good control)", () => {
    for (const market of [AUCTION, BUY_NOW]) {
      // Control: with the slot, the button is findable. If this half fails, the absence half
      // below is measuring nothing.
      mount(renderMarket(market));
      expect(
        bidButton(),
        `control: ${market.mode} with a slot must render the button`,
      ).not.toBeNull();

      // Absence: identical fixture, slot gone — the button must be gone with it.
      mount(renderMarket({ ...market, slot: null }));
      expect(bidButton(), `${market.mode} without a slot must NOT render a button`).toBeNull();
      expect(document.querySelector("[data-bid-form]")).toBeNull();
      // And the page says why, rather than silently showing less.
      expect(document.querySelector("[data-no-slot]")).not.toBeNull();
    }
  });

  /**
   * 🔴 D36 again, one level up: the payment sheet rides INSIDE the purchase-control branch, so a
   * market with no concrete slot datetime renders no card box either.
   *
   * Stated separately from the button because the failure it guards is a different one: a sheet
   * rendered beside the "nothing is for sale" note would be a card form under a page that just
   * said there is nothing to buy — and unlike a stray bid button, it would look deliberate.
   */
  it("renders no payment sheet where it renders no purchase control", () => {
    const panel: CheckoutPanel = {
      kind: "bid",
      tos: "2026-09-01",
      privacy: "2026-09-01",
      signedIn: false,
      hidden: true,
    };
    // Control: with a slot, both the button and the sheet are there.
    mount(renderMarket(AUCTION, panel));
    expect(bidButton()).not.toBeNull();
    expect(document.querySelector("[data-checkout]")).not.toBeNull();
    expect(document.querySelector("[data-payment-element]")).not.toBeNull();

    // Absence: no slot, no button — and no card box.
    mount(renderMarket({ ...AUCTION, slot: null }, panel));
    expect(bidButton()).toBeNull();
    expect(document.querySelector("[data-checkout]")).toBeNull();

    // A paused seller sells nothing either (D43), so the same holds there.
    mount(renderMarket(PAUSED, panel));
    expect(document.querySelector("[data-checkout]")).toBeNull();
  });

  it("tells the bid form which lane its submit takes", () => {
    // Direct: today's behaviour, byte for byte — the form POSTs the money lane itself.
    mount(renderMarket(AUCTION));
    expect(document.querySelector("[data-bid-form]")?.getAttribute("data-checkout-mode")).toBe(
      "direct",
    );
    expect(document.querySelector("[data-checkout]")).toBeNull();

    // Element: the form hands the amount to the checkout client instead. The attribute is what
    // the market script reads, so it is declared in the markup rather than inferred from whether
    // some global happens to exist by the time somebody clicks.
    mount(
      renderMarket(AUCTION, {
        kind: "bid",
        tos: "2026-09-01",
        privacy: "2026-09-01",
        signedIn: false,
        hidden: true,
      }),
    );
    expect(document.querySelector("[data-bid-form]")?.getAttribute("data-checkout-mode")).toBe(
      "element",
    );
  });

  it("keeps the payment sheet closed until somebody asks for it", () => {
    mount(
      renderMarket(AUCTION, {
        kind: "bid",
        tos: "2026-09-01",
        privacy: "2026-09-01",
        signedIn: false,
        hidden: true,
      }),
    );
    // Most visitors to a seller page came to read it. A card box open under every one of them
    // would be asking for a card from everybody who arrived.
    expect(document.querySelector<HTMLElement>("[data-checkout]")?.hidden).toBe(true);
  });

  /** The handle comes from a URL and the payload from upstream; both interpolate escaped. */
  it("escapes interpolated text", () => {
    mount(renderMarket({ ...AUCTION, seller: `<img src=x onerror=alert(1)>` }));
    expect(document.querySelector("img")).toBeNull();
    expect(document.querySelector(".market-handle")?.textContent).toContain("<img");
  });

  /**
   * The handle is printed ONCE on a seller's page.
   *
   * With no card the panel is the page's identity, so it opens with the page's h1 — the handle,
   * written as an address, `@maria`, the way the card and the held-handle page write it. Under a
   * card it opened with `<h1>maria</h1>` as well, two inches below the card's `@maria`: the same
   * identity twice, and the page's only heading was the slug. Now the card holds the h1 and the
   * panel opens with its block heading.
   */
  it("carries the page's h1 only when no card stands above it", () => {
    mount(renderMarket(AUCTION));
    const h1 = document.querySelectorAll("h1");
    expect(h1).toHaveLength(1);
    expect(h1[0]?.textContent).toBe("@maria");
    expect(h1[0]?.classList.contains("market-handle")).toBe(true);
    expect(document.querySelector(".market-title")).toBeNull();

    mount(renderMarket(AUCTION, null, { pageHeading: false, discloseKind: false }));
    expect(document.querySelector("h1")).toBeNull();
    const title = document.querySelector("h2.market-title");
    expect(title?.textContent).toBe("Buy time");
    // The route's wrapper names its section by this id.
    expect(title?.id).toBe("market-title");
    // The handle is nowhere in the panel's visible text — the card above has said it.
    expect(document.querySelector(".market-head")?.textContent).not.toContain("maria");
    // …and every hook the market script and the checkout read is exactly where it was.
    const root = document.querySelector("[data-market]");
    expect(root?.getAttribute("data-live-topics")).toBe("seller/maria");
    expect(root?.getAttribute("data-seller")).toBe("maria");
    for (const hook of ["[data-leader]", "[data-min-bid]", "[data-close]", "[data-slot-range]"]) {
      expect(document.querySelector(hook), hook).not.toBeNull();
    }
    expect(document.querySelector("[data-bid-form]")?.getAttribute("data-seller")).toBe("maria");
  });

  it("keeps the machine-readable kind when the card has the visible one (D54)", () => {
    mount(
      renderMarket({ ...AUCTION, kind: "agent" }, null, {
        pageHeading: false,
        discloseKind: false,
      }),
    );
    expect(document.querySelector("[data-market]")?.getAttribute("data-kind")).toBe("agent");
    expect(document.querySelector(".profile-kind")).toBeNull();
    // The control: with no card the panel shows the pill as well.
    mount(renderMarket({ ...AUCTION, kind: "agent" }));
    expect(document.querySelector(".profile-kind")?.textContent).toBe("Agent");
  });

  it("carries the live topic for this seller in the markup", () => {
    mount(renderMarket(AUCTION));
    expect(document.querySelector("[data-market]")?.getAttribute("data-live-topics")).toBe(
      "seller/maria",
    );
  });
});

describe("the view's formatters", () => {
  it("formats money from minor units without dividing", () => {
    expect(moneyMinor(9_950, "USD")).toBe("$99.50");
    expect(moneyMinor(5, "USD")).toBe("$0.05");
    expect(moneyMinor(123_456_789, "USD")).toBe("$1,234,567.89");
    // Not our symbol to guess: explicit code beats a wrong glyph.
    expect(moneyMinor(9_950, "EUR")).toBe("99.50 EUR");
  });

  it("formats instants by slicing the RFC3339 the server sent — no timezone arithmetic", () => {
    expect(utcStamp("2026-09-01T13:45:00Z")).toBe("2026-09-01 13:45 UTC");
    // Something unrecognisable passes through rather than formatting as nonsense.
    expect(utcStamp("soon")).toBe("soon");
  });

  it("compresses a same-day slot and spells out a multi-day one", () => {
    expect(slotRange(SLOT)).toBe("2026-09-01 15:00–16:00 UTC");
    expect(slotRange({ start: "2026-09-01T15:00:00Z", end: "2026-09-02T15:00:00Z" })).toBe(
      "2026-09-01 15:00 → 2026-09-02 15:00 UTC",
    );
  });

  // These four are CALENDAR durations — a 24-hour day, a 7-day week. They are kept because the
  // fall-through arithmetic still owns them and a change to it should be caught. What they are
  // not is a test of the product: no listing on Ever Now can carry 86_400_000_000_000 nanoseconds,
  // which is why the case below had to be written separately.
  it("labels blocks in the unit a person reads", () => {
    expect(blockLabel(900_000_000_000)).toBe("15-minute block");
    expect(blockLabel(3_600_000_000_000)).toBe("1-hour block");
    expect(blockLabel(86_400_000_000_000)).toBe("1-day block");
    expect(blockLabel(604_800_000_000_000)).toBe("1-week block");
  });

  /**
   * Every rung the ladder ACTUALLY produces — the seven values of `SlotPreset::duration`
   * (`crates/core/src/slot.rs`), whose day, week and month are working time: 8 h, 40 h, 176 h.
   *
   * The case above pins only calendar values, and that is exactly why a real defect lived on a
   * live buyer-facing page with a green suite: `blockLabel` divided by 24 and by 7, so the ladder's
   * day rendered as "8-hour block", its week as "1.7-day block", and its **month as "1-week
   * block"** — a 176-hour commitment described as a 40-hour one, next to the button that charges
   * for it. A test that never asks the function the question the product asks it cannot fail.
   *
   * The four short rungs are the control: they are plain clock time, they go through the same
   * arithmetic that was wrong for the long ones, and they must still come out unchanged — so a
   * green run here is not "the lookup swallowed everything".
   */
  it("labels every rung the ladder actually produces, in the ladder's own working hours", () => {
    expect(blockLabel(360_000_000_000)).toBe("6-minute block");
    expect(blockLabel(900_000_000_000)).toBe("15-minute block");
    expect(blockLabel(1_800_000_000_000)).toBe("30-minute block");
    expect(blockLabel(3_600_000_000_000)).toBe("1-hour block");
    expect(blockLabel(28_800_000_000_000)).toBe("1-day block (8 working hours)");
    expect(blockLabel(144_000_000_000_000)).toBe("1-week block (40 working hours)");
    expect(blockLabel(633_600_000_000_000)).toBe("1-month block (176 working hours)");
  });

  /**
   * The rendered page, not just the formatter. `blockLabel` reaches a buyer through exactly one
   * seam — the "Block" fact row of a buy-now market — and asserting on the markup is what proves
   * the seam still carries the corrected string rather than the formatter having been fixed in
   * isolation. The absence assertion carries its own control: the month's label must be present,
   * and the wrong one must not be.
   */
  it("renders a MONTH listing's block as a month on the buyer's page, not as a week", () => {
    const html = renderMarket({ ...BUY_NOW, block_nanos: 633_600_000_000_000 });
    expect(html).toContain("1-month block (176 working hours)");
    expect(html).not.toContain("1-week block");
  });

  /**
   * D35, on the surface where a buyer decides. The ruling requires the no-quality-warranty
   * disclosure "stated prominently, in plain English" wherever that happens, with
   * exact words: §C's one-liner under the rate, §B's
   * short version above the control that takes the money.
   *
   * Asserted clause by clause rather than by one substring, because the pressure this ruling
   * anticipates is softening rather than deletion — the copy says so itself, and D35.3 makes
   * weakening it a product decision. A test that checked only "some warning is present" would stay
   * green through "Ever Now cannot always ensure the quality of a seller's work".
   */
  it("states D35's one-liner under the rate, on every mode", () => {
    for (const market of [AUCTION, BUY_NOW, PAUSED]) {
      mount(renderMarket(market));
      const note = document.querySelector("[data-quality-note]");
      expect(note, `no quality note on a ${market.mode} market`).not.toBeNull();
      expect(note?.textContent).toContain("Ever Now doesn't vet sellers or guarantee their work.");
      expect(note?.querySelector("a")?.textContent).toContain("What we do and don't guarantee");
    }
  });

  it("states D35's short version above the button that takes the money, naming the seller", () => {
    // Direct mode: this form's own submit is the control that commits, so §B belongs here.
    mount(renderMarket(BUY_NOW));
    const warning = document.querySelector("[data-bid-quality]");
    expect(warning).not.toBeNull();
    const text = warning?.textContent?.replace(/\s+/g, " ") ?? "";
    expect(text).toContain("You're buying 1 hour of sam's time, not a result.");
    expect(text).toContain("Ever Now doesn't vet sellers or guarantee the quality of their work.");
    expect(text).toContain(
      "If they don't show up, you get your money back; if you're disappointed, that's between you and them.",
    );
    expect(text).toContain("Only buy time from people you've checked out.");
    for (const hedge of ["cannot always", "we may not", "do our best"]) {
      expect(text).not.toContain(hedge);
    }

    // It reads BEFORE the control, in document order — a warning under the button is not a warning.
    const order = document.body.innerHTML;
    expect(order.indexOf("data-bid-quality")).toBeLessThan(order.indexOf("data-bid-submit"));
  });

  it("takes the auction lane's duration from the slot it is selling, which has no block_nanos", () => {
    // `AuctionMarket` carries no `block_nanos` — the round froze its terms and the seller's
    // current listing may since have changed. The slot being sold is the honest source, and it is
    // the same start and end the commitment line above the form already shows.
    mount(renderMarket(AUCTION));
    expect(
      document.querySelector("[data-bid-quality]")?.textContent?.replace(/\s+/g, " "),
    ).toContain("You're buying 1 hour of maria's time");
  });

  it("does not repeat D35 §B beside the payment sheet that already carries it", () => {
    // In element mode the sentence arrives from the API, server-authored
    // (`crates/checkout/src/disclosures.rs`), and is written into the sheet's disclosure list.
    // Rendering it here too would put the identical paragraph twice on one screen.
    const panel: CheckoutPanel = {
      kind: "bid",
      tos: "2026-09-01",
      privacy: "2026-09-01",
      signedIn: false,
      hidden: true,
    };
    mount(renderMarket(BUY_NOW, panel));
    expect(document.querySelector("[data-bid-quality]")).toBeNull();
    // The controls this absence depends on: the sheet IS there to carry it, the list it lands in
    // exists, and the one-liner under the rate is still shown. Without these three, "no §B here"
    // would also be satisfied by a page that dropped the disclosure entirely.
    expect(document.querySelector("[data-checkout]")).not.toBeNull();
    expect(document.querySelector("[data-checkout-disclosures]")).not.toBeNull();
    expect(document.querySelector("[data-quality-note]")).not.toBeNull();
  });
});

// ── The buyer learns the total BEFORE the click, on both lanes ───────────────────────────────
//
// The idle lane always did: "Price $20.00 · You'll be charged $21.00", rendered above the form.
// The auction lane, in the same component, showed the buyer no number at all — the amount field
// was followed by "A 5% buyer fee is added on top of a winning bid", and typing into the box
// changed no text anywhere on the page. The total first appeared AFTER "Place bid" opened the pay
// step, where the disclosure set is excellent and correct. One product, two answers to when a
// buyer learns what they will pay, on the two halves of one control.
describe("the auction lane's charge preview", () => {
  it("prints the server's total for the minimum, before anything is typed", () => {
    mount(renderMarket(AUCTION));
    const preview = document.querySelector("[data-charge-preview]");
    expect(preview, "the auction form must state a total").not.toBeNull();
    const charged = preview?.querySelector("[data-charged]");
    // The FIGURE is the server's `charged_at_minimum_minor`, not arithmetic this file did: the
    // first paint has to be right with no script running at all.
    expect(charged?.getAttribute("data-minor")).toBe(String(AUCTION.charged_at_minimum_minor));
    expect(charged?.textContent).toBe(moneyMinor(7_938, "USD"));
    expect(preview?.textContent).toContain("You'll be charged");
    // And the rate, for the script that keeps it following the box.
    expect(preview?.getAttribute("data-fee-bps")).toBe("500");
  });

  it("states the rate from the payload, never as a literal", () => {
    // 7.5% — a rate nobody has ruled, which is the point: a client that hard-coded "5%" would
    // render the same sentence for both fixtures and this test would be unable to tell.
    mount(renderMarket({ ...AUCTION, buyer_fee_bps: 750 }));
    const text = document.querySelector("[data-market]")?.textContent ?? "";
    expect(text).toContain("7.50% buyer fee");
    expect(text).not.toContain("5% buyer fee is added on top of a winning bid.");
  });

  it("says nothing rather than inventing a total when the payload carries no rate", () => {
    // An older API. The panel degrades to the rule without the number — never to a figure this
    // page made up, because this is the number a buyer decides on.
    const { buyer_fee_bps: _rate, charged_at_minimum_minor: _total, ...older } = AUCTION;
    mount(renderMarket(older));
    expect(document.querySelector("[data-charge-preview]")).toBeNull();
    // The control: the fee is still disclosed, so "no preview" is not "no disclosure".
    expect(document.querySelector("[data-market]")?.textContent).toContain("buyer fee");
  });

  it("does not repeat itself on the idle lane, which already prints the total as a fact", () => {
    mount(renderMarket(BUY_NOW));
    // Two "You'll be charged" figures two inches apart is the page saying one number twice.
    expect(document.querySelectorAll("[data-charged]").length).toBe(1);
    expect(document.querySelector("[data-charge-preview]")).toBeNull();
    // The control: the idle lane's own fact is there, so this absence is about duplication and
    // not about the idle lane having lost its total.
    expect(document.querySelector("[data-charged]")?.getAttribute("data-minor")).toBe(
      String(BUY_NOW.charged_at_floor_minor),
    );
  });
});

// ── The copy pass ────────────────────────────────────────────────────────────────────────────
//
// No em dash on any page, and the explanations a page carries but does not lead
// with go to fine print. Both are asserted on what a reader actually gets: the visible text and
// the attributes a browser shows (a tooltip) or reads out (an accessible name).
describe("the market panel's copy rules", () => {
  /** Everything a reader sees or hears: the text, and every tooltip and accessible name. */
  const readerText = () =>
    [
      document.body.textContent ?? "",
      ...[...document.querySelectorAll("[title], [aria-label], [alt]")].flatMap((node) =>
        ["title", "aria-label", "alt"].map((name) => node.getAttribute(name) ?? ""),
      ),
    ].join("\n");

  it("prints no em dash anywhere a reader sees it, on every mode", () => {
    const markets = [
      AUCTION,
      { ...AUCTION, paused: true },
      { ...AUCTION, slot: null },
      BUY_NOW,
      { ...BUY_NOW, escrow: true },
      PAUSED,
    ];
    for (const market of markets) {
      for (const options of [{}, { pageHeading: false, discloseKind: false }]) {
        mount(renderMarket(market, null, options));
        // The control: this is a rendered panel with its disclosure in it, so "no dash" is a fact
        // about the copy and not about an empty mount.
        expect(said()).toContain("Ever Now doesn't vet sellers or guarantee their work.");
        expect(readerText(), `${market.mode} panel`).not.toContain("—");
      }
    }
  });

  it("sets the disclosures and the fee rules as fine print, and keeps the total full size", () => {
    mount(renderMarket(AUCTION));
    // D35's two disclosures stay on the page (§C under the rate, §B above the button), quieter.
    expect(document.querySelector("[data-quality-note]")?.classList.contains("fineprint")).toBe(
      true,
    );
    expect(document.querySelector("[data-bid-quality]")?.classList.contains("fineprint")).toBe(
      true,
    );
    expect(document.querySelector("[data-increment-rule]")?.classList.contains("fineprint")).toBe(
      true,
    );
    // The number a buyer decides on is not fine print.
    expect(document.querySelector("[data-charge-preview]")?.classList.contains("fineprint")).toBe(
      false,
    );
    // §C is the panel's last line: under the rate, and under the button too, at the foot.
    const live = document.querySelector(".market-live");
    expect(live?.lastElementChild?.hasAttribute("data-quality-note")).toBe(true);
  });
});

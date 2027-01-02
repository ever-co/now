// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the attention strip's brain (`src/dashboard/attention.ts`) — an overview in, the
 * ranked to-do list out.
 *
 * ORDER is what most of these hold. The ranking is a product ruling, not an artefact of the order
 * the loops happen to be written in: money waiting on the user's own answer outranks lost
 * standing, which outranks the states that block selling. A suite that only checked membership
 * would stay green through a reshuffle that changes what the user reads first.
 *
 * The quiet dashboard — no items at all — is the common case and the easiest to break silently,
 * so it carries its known-good control in the same test (constitution VII): the same fixture with
 * one thing pending must produce exactly one item, proving the empty result is a verdict and not
 * a fixture that could never have produced anything.
 */
import { describe, expect, it } from "vitest";

import { attentionItems } from "./dashboard/attention";
import type { Account, ListingView, Overview, Position, SlotSummary } from "./server/my";

const SLOT_ID = "01JA6R3ZK9WX5M2Q8TDVH4CNPB";

const ACCOUNT: Account = {
  id: "01JA6R3ZK9WX5M2Q8TDVH4CNPC",
  email: "maya@example.dev",
  handle: "maya",
};

const LIVE_LISTING: ListingView = {
  seller: "maya",
  mode: "buy_now",
  floor_minor: 6_000,
  currency: "USD",
  charged_at_floor_minor: 6_300,
  block_nanos: 3_600_000_000_000,
  slot: null,
  escrow: true,
};

/** Written out rather than spread from the live one: `mode` is the union's discriminant. */
const PAUSED_LISTING: ListingView = {
  seller: "maya",
  mode: "paused",
  floor_minor: 6_000,
  currency: "USD",
  charged_at_floor_minor: 6_300,
  block_nanos: 3_600_000_000_000,
  slot: null,
  escrow: true,
};

const slot = (id: string, release_state: string): SlotSummary => ({
  id,
  seller: "maya",
  amount_minor: 6_000,
  charged_minor: 6_300,
  currency: "USD",
  start_at: "2026-09-01T15:00:00Z",
  end_at: "2026-09-01T16:00:00Z",
  // A slot status the API can actually produce (`scheduled`/`running`/`done`/`moved` in the
  // auction store). "won" is a BID outcome; a fixture that spells it would compile and teach the
  // next reader a wire value that does not exist.
  status: "scheduled",
  release_state,
  release_at: "2026-09-04T16:00:00Z",
  // D79's close, which the API states on every sale rather than letting a page derive it. The
  // strip needs it for the non-escrow lane, where `release_at` is null because nothing is being
  // held back — see `dashboard-refusal.test.ts` for the predicate itself.
  refusal_closes_at: "2026-09-01T18:00:00Z",
  // D86: settlement is the fact every counterparty disclosure gates on. These fixtures are
  // about the ESCROW gate, which is on the other side of the slot, so they sit before it.
  settled: false,
  settled_at: null,
});

/** Inside the refusal window of the slot above: it ends 16:00, D79 shuts it at 18:00. */
const INSIDE_THE_WINDOW = new Date("2026-09-01T17:00:00Z");

const position = (rank: number, parts: Partial<Position> = {}): Position => ({
  tag: "rust",
  locale: "",
  market: "human",
  mine_minor: 2_500,
  currency: "USD",
  rank,
  top_minor: 4_000,
  ...parts,
});

/** The rank minima the API states — two fields, both $5 today (D55 entry, D90 climb). */
const RANK_POLICY = { entry_minor: 500, top_up_minor: 500, currency: "USD" } as const;

/** A quiet dashboard — handle claimed, listing live, nothing pending. Tests vary one part. */
function overviewWith(parts: Partial<Overview> = {}): Overview {
  return {
    // The envelope the API stamps on every overview: the payload shape, and when the
    // picture was taken. Fixed here rather than read from the clock so a test that renders the
    // stamp asserts a value it chose.
    schema_version: 4,
    as_of: "2026-09-06T09:00:00Z",
    // No cap by default, so a tile that appeared unconditionally would show up in every test
    // here rather than only in the one that asks for it.
    board_hours: null,
    account: ACCOUNT,
    listing: LIVE_LISTING,
    sales: [],
    purchases: [],
    bids: [],
    profile: null,
    claims: [],
    rank_policy: RANK_POLICY,
    ...parts,
  };
}

describe("the attention strip", () => {
  it("says nothing when nothing needs the user — the quiet dashboard is the common case", () => {
    expect(attentionItems(overviewWith())).toEqual([]);
    // The control: the same fixture with one thing pending does produce an item, so the empty
    // result above is a verdict about the data, not a fixture that never speaks.
    const pending = attentionItems(overviewWith({ purchases: [slot(SLOT_ID, "pending")] }));
    expect(pending).toHaveLength(1);
    expect(pending[0]?.key).toBe(`gate-${SLOT_ID}`);
  });

  it("names a trial to pay and trial requests to answer, each with its door", () => {
    const items = attentionItems(overviewWith({ trials: { to_decide: 1, to_pay: 2 } }));
    expect(items.map((item) => [item.key, item.href])).toEqual([
      ["trials-to-pay", "?view=purchases#trials"],
      ["trials-to-decide", "?view=sales#trial-requests"],
    ]);
    expect(items[0]?.text).toContain("2 trials");
    expect(items[1]?.text).toContain("Somebody asked you");
    // The control: none waiting says nothing.
    expect(attentionItems(overviewWith({ trials: { to_decide: 0, to_pay: 0 } }))).toEqual([]);
  });

  it("ranks a purchase gate above an outbid claim — money on your answer comes first", () => {
    const items = attentionItems(
      overviewWith({ purchases: [slot(SLOT_ID, "pending")], claims: [position(2)] }),
    );

    expect(items.map((item) => item.key)).toEqual([`gate-${SLOT_ID}`, "outbid-rust--human"]);
    expect(items[0]?.href).toBe("?view=purchases");
    expect(items[0]?.cta).toBe("Answer");
  });

  it("holds the whole ranking, not just its first step", () => {
    // Every cause at once. Pairwise tests leave the middle of the order free to drift: with only
    // gate-before-outbid pinned, swapping the selling and releasing blocks — or hoisting either
    // above the outbid one — changes what the user reads first and stays green.
    const items = attentionItems(
      overviewWith({
        purchases: [slot(SLOT_ID, "pending")],
        claims: [position(2)],
        listing: PAUSED_LISTING,
        sales: [slot("sale-1", "pending")],
      }),
    );

    expect(items.map((item) => item.key)).toEqual([
      `gate-${SLOT_ID}`,
      "outbid-rust--human",
      "paused",
      "releasing",
    ]);
  });

  it("states both amounts on a passed claim — what you paid and what #1 paid", () => {
    const items = attentionItems(overviewWith({ claims: [position(2)] }));

    expect(items).toHaveLength(1);
    expect(items[0]?.text).toBe("Outranked on rust: you have paid $25.00 today, #1 has $40.00.");
    // The link carries the TAG, not just the panel. Landing on the boards view with an
    // empty claim form would make the one fact the item already knows be retyped by the person it
    // was telling to act. `claim_tag` is the hand-off the boards panel already reads.
    expect(items[0]?.href).toBe("?view=tags&claim_tag=rust");
    expect(items[0]?.cta).toBe("Top up");
  });

  /**
   * C1, on the surface that had been breaking it.
   *
   * `docs/product/vocabulary.md` splits the vocabulary — a rank position is CLAIMED,
   * a slot is BID on — and records that split as a compliance requirement rather than a style
   * preference. This item is merchant-facing copy in the rank lane and said "Outbid on rust"
   * with a "Raise" button, which describes buying a board position as losing an auction.
   *
   * Asserted as an absence WITH its control: the same render demonstrably produces the tag, the
   * amounts and a call to action, so the missing words are a fact about the copy rather than
   * about an empty item.
   */
  it("never calls a rank claim a bid", () => {
    const items = attentionItems(overviewWith({ claims: [position(2)] }));
    const said = `${items[0]?.text} ${items[0]?.cta}`;
    expect(said).toContain("rust"); // the control: this render produced real copy
    expect(said).not.toMatch(/bid/i);
    expect(said).not.toMatch(/\bauction/i);
    expect(said).not.toMatch(/\braise\b/i);
    // The known-bad control, and the near-miss it exists to avoid: `/\bbid/i` does NOT match
    // "Outbid" — there is no word boundary inside the word — so a gate written that way would
    // have been green about the exact string it was added to catch.
    expect("Outbid on rust").toMatch(/bid/i);
    expect("Outbid on rust").not.toMatch(/\bbid/i);
  });

  it("escapes a tag that would otherwise change the query it is put into", () => {
    // Tags are lowercase letters, digits and hyphens by the claim form's own shape check, so this
    // is belt and braces — but the value reaches a URL, and a value that reaches a URL unescaped
    // is one `&` away from being a second parameter.
    const items = attentionItems(overviewWith({ claims: [position(2, { tag: "a b&view=sell" })] }));
    expect(items[0]?.href).toBe("?view=tags&claim_tag=a%20b%26view%3Dsell");
  });

  it("leaves #1 alone — rank 1 is not a to-do", () => {
    expect(attentionItems(overviewWith({ claims: [position(1)] }))).toEqual([]);
    // The control: the same board one rank lower does raise the item, proving the absence above
    // is about the rank and not about claims being read at all.
    const outbid = attentionItems(overviewWith({ claims: [position(2)] }));
    expect(outbid.map((item) => item.key)).toEqual(["outbid-rust--human"]);
  });

  it("names the selling state that blocks money — paused or no listing, never both", () => {
    const paused = attentionItems(overviewWith({ listing: PAUSED_LISTING }));
    expect(paused.map((item) => item.key)).toEqual(["paused"]);
    expect(paused[0]?.href).toBe("?view=sell");
    expect(paused[0]?.cta).toBe("Resume");

    const missing = attentionItems(overviewWith({ listing: null }));
    expect(missing.map((item) => item.key)).toEqual(["no-listing"]);
    expect(missing[0]?.cta).toBe("Create");
    // Each half is the other's control: both selling causes reach the strip, and the equality
    // above pins that exactly one of them fires per overview.
  });

  it("asks nothing of an account with no handle — there is nothing to sell yet", () => {
    const seller = { ...ACCOUNT, handle: null };
    const items = attentionItems(
      overviewWith({ account: seller, listing: null, sales: null, claims: null }),
    );

    expect(items).toEqual([]);
    // The control: the identical fixture with a handle claimed does ask for a listing, so the
    // silence above is the missing handle, not the missing listing.
    const claimed = attentionItems(overviewWith({ listing: null, sales: null, claims: null }));
    expect(claimed.map((item) => item.key)).toEqual(["no-listing"]);
  });

  it("summarises sales releasing on silence in one item, counted and pluralised", () => {
    const one = attentionItems(overviewWith({ sales: [slot("sale-1", "pending")] }));
    expect(one).toHaveLength(1);
    expect(one[0]?.text).toBe("Money from 1 sale releases on buyer silence.");
    expect(one[0]?.href).toBe("?view=sales");

    const many = attentionItems(
      overviewWith({
        sales: [slot("sale-1", "pending"), slot("sale-2", "released"), slot("sale-3", "pending")],
      }),
    );
    // Three sales, one item: the strip counts the pending ones and never lists them.
    expect(many).toHaveLength(1);
    expect(many[0]?.text).toBe("Money from 2 sales releases on buyer silence.");
  });

  /**
   * The lane the strip was silent on. `release_state === "pending"` is the ESCROW gate, a seller
   * opt-in that defaults off and that 53 of the 60 seeded slots do not carry — so on the ordinary
   * purchase, the one the checkout promised a refusal on, the strip whose entire job is "money
   * waiting on your answer" said nothing at all.
   *
   * The two clock cases are each other's control: the same slot, the same fixture, one instant
   * inside D79's window and one after it. Without the second, "the item appears" would also be
   * satisfied by an item that never goes away.
   */
  it("raises the ordinary, non-escrow purchase while its refusal window is open", () => {
    const items = attentionItems(
      overviewWith({ purchases: [slot(SLOT_ID, "none")] }),
      INSIDE_THE_WINDOW,
    );
    expect(items).toHaveLength(1);
    expect(items[0]?.key).toBe(`gate-${SLOT_ID}`);
    // The sentence names only the control this row actually has: `confirm_release` is escrow-only
    // and would answer 409 here, so the strip may not send the buyer looking for a Confirm button.
    expect(items[0]?.text).toContain("tell us if the time was not given");
    expect(items[0]?.text).not.toContain("confirm the time was given");
  });

  it("drops it once the refusal window has closed — the item is not permanent furniture", () => {
    const after = attentionItems(
      overviewWith({ purchases: [slot(SLOT_ID, "none")] }),
      new Date("2026-09-01T18:01:00Z"),
    );
    expect(after).toEqual([]);
    // …and before the slot has even ended, there is nothing to answer yet either.
    const before = attentionItems(
      overviewWith({ purchases: [slot(SLOT_ID, "none")] }),
      new Date("2026-09-01T15:30:00Z"),
    );
    expect(before).toEqual([]);
  });

  it("still names both controls on an escrowed gate, which has both", () => {
    const items = attentionItems(
      overviewWith({ purchases: [slot(SLOT_ID, "pending")] }),
      INSIDE_THE_WINDOW,
    );
    expect(items[0]?.text).toContain("confirm the time was given, or dispute it");
  });
});

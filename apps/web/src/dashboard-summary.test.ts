// SPDX-License-Identifier: Apache-2.0
/**
 * Tests for the overview's summary halves (`src/dashboard/summary.ts`) — the stat tiles, the
 * recent-activity list, the section nav and the onboarding checklist.
 *
 * What these hold, and why each needs holding:
 *
 *  - **A tile is a fact that happened.** The empty result is the page's ENTIRE empty-state
 *    predicate — the route swaps in the checklist on `statTiles(...).length === 0` — so a tile
 *    that started emitting a zero would silently delete the onboarding state for every new
 *    account. Every emptiness assertion here carries its known-good control (constitution VII).
 *  - **Minor units are never added across currencies.** 100 cents plus 100 pence is 200 of
 *    nothing. Only USD exists today (D72), which is exactly why the guard has to be tested rather
 *    than assumed: nothing in production would notice it rotting.
 *  - **Activity ORDER is the contract**, the same way the attention strip's ranking is. Sales and
 *    purchases arrive as two lists and leave as one, newest slot first; a suite that only checked
 *    membership would stay green through a merge that shows the oldest thing first.
 *  - **Every view is reachable, and every sidebar entry is a view.** The dashboard shows one panel
 *    at a time and the shell's sidebar switches between them, so these two
 *    lists live in files that cannot import each other's direction and are pinned equal here.
 *    `e2e/dashboard.spec.ts` proves the other half a unit test cannot see: that following an entry
 *    actually renders its panel.
 */
import { describe, expect, it } from "vitest";
import { slotStateText } from "./dashboard/slot-state";
import {
  counterpartyHref,
  counterpartyName,
  DASH_VIEWS,
  durationText,
  onboardingSteps,
  pauseControl,
  recentActivity,
  resolveView,
  setupIntro,
  slotSeconds,
  statTiles,
  unknownView,
  viewNeedsHandle,
} from "./dashboard/summary";
import type {
  Account,
  BidSummary,
  ListingView,
  MyProfile,
  Overview,
  Position,
  SlotSummary,
} from "./server/my";
import { navItems } from "./shell/nav";

const ACCOUNT: Account = {
  id: "01JA6R3ZK9WX5M2Q8TDVH4CNPC",
  email: "maya@example.dev",
  handle: "maya",
};

const LISTING: ListingView = {
  seller: "maya",
  mode: "buy_now",
  floor_minor: 6_000,
  currency: "USD",
  charged_at_floor_minor: 6_300,
  block_nanos: 3_600_000_000_000,
  slot: null,
  escrow: false,
};

/** One sold or bought slot. `start`/`end` are the only clock the wire carries, so they matter. */
function slot(parts: Partial<SlotSummary> & { id: string }): SlotSummary {
  return {
    seller: "maya",
    amount_minor: 6_000,
    charged_minor: 6_300,
    currency: "USD",
    start_at: "2026-09-01T15:00:00Z",
    end_at: "2026-09-01T16:00:00Z",
    // A status the auction store can actually produce — a fixture that spells an invented one
    // teaches the next reader a wire value that does not exist.
    status: "scheduled",
    release_state: "none",
    release_at: null,
    settled: false,
    settled_at: null,
    ...parts,
  };
}

function position(parts: Partial<Position> = {}): Position {
  return {
    tag: "rust",
    locale: "",
    market: "human",
    mine_minor: 2_500,
    currency: "USD",
    rank: 1,
    top_minor: 2_500,
    ...parts,
  };
}

function profile(parts: Partial<MyProfile> = {}): MyProfile {
  return {
    handle: "maya",
    display_name: null,
    bio: null,
    tagline: null,
    intake: null,
    kind: "human",
    // One buyer at a time — the ruled default (D54 §2 / D56): what a seller who has declared
    // nothing serves, and the only value a person may hold.
    concurrency: 1,
    links: [],
    // A card with no picture, at version 1 — the state a profile is in the moment it is written,
    // and the one every seeded profile is in.
    avatar_url: null,
    version: 1,
    ...parts,
  };
}

/**
 * The rank minima the API states. Both are $5 and they are two fields, because D90 §2
 * reserves moving one without the other — a fixture that collapsed them would let a
 * client read the wrong one and stay green.
 */
const RANK_POLICY = { entry_minor: 500, top_up_minor: 500, currency: "USD" } as const;

/** A brand-new account: signed in, no handle, nothing anywhere. Tests add exactly one thing. */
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
    account: { ...ACCOUNT, handle: null },
    listing: null,
    sales: null,
    purchases: [],
    // Not nullable, unlike `sales`: bidding needs no handle, so the panel exists for every
    // signed-in account from its first bid.
    bids: [],
    profile: null,
    claims: null,
    rank_policy: RANK_POLICY,
    ...parts,
  };
}

/** The same account with a handle claimed — the seller half of the payload exists but is empty. */
function sellerOverview(parts: Partial<Overview> = {}): Overview {
  return overviewWith({ account: ACCOUNT, sales: [], claims: [], ...parts });
}

/** One standing bid — enough to make "nothing has happened on this account" false. */
const BID: BidSummary = {
  id: "01JA6R3ZK9WX5M2Q8TDVH4CNPD",
  seller: "maya",
  amount_minor: 6_000,
  charged_minor: 6_300,
  currency: "USD",
  outcome: "leading",
  placed_at: "2026-09-01T12:00:00Z",
  round_status: "open",
  scheduled_close: "2026-09-01T14:00:00Z",
  slot_id: null,
  money_state: null,
  money_position: null,
  rebid_minor: null,
};

describe("the sentence over the setup list", () => {
  it("does not tell a bidder that nothing has happened on their account", () => {
    // The defect: `statTiles` is empty for an account whose only activity is a STANDING BID — no
    // sale, no purchase, no claim, no click — so the route showed the seller onboarding checklist
    // under "nothing has happened on this account yet". Their money is in that bid.
    const bidding = setupIntro(overviewWith({ bids: [BID] }));
    expect(bidding.key).toBe("bidding");
    expect(bidding.text).not.toContain("Nothing has happened");
    expect(bidding.text).toContain("bids");

    // The control: with the bid removed and everything else identical, the original sentence is
    // still the right one — so the branch above is about the bid and not about the function
    // having stopped saying it at all.
    expect(setupIntro(overviewWith()).key).toBe("new");
    expect(setupIntro(overviewWith()).text).toContain("Nothing has happened");
  });

  it("tells a listed seller they are waiting on a buyer, not on themselves", () => {
    const listed = setupIntro(sellerOverview({ listing: LISTING }));
    expect(listed.key).toBe("listed");
    expect(listed.text).toContain("listed and selling");
    // A handle with no listing is still setting up, which is the sentence the checklist is for.
    expect(setupIntro(sellerOverview({ listing: null })).key).toBe("new");
  });

  it("puts the bidder's sentence above the seller's when both are true", () => {
    // Ordering IS the contract here: someone who both bids and sells reads about their live money
    // first. A branch order that put "listed" first would bury the standing bid.
    const both = setupIntro(sellerOverview({ listing: LISTING, bids: [BID] }));
    expect(both.key).toBe("bidding");
  });
});

describe("slot durations", () => {
  it("measures a slot in whole seconds, and refuses to guess at a broken pair", () => {
    expect(slotSeconds({ start_at: "2026-09-01T15:00:00Z", end_at: "2026-09-01T16:30:00Z" })).toBe(
      5_400,
    );
    // Each of these would otherwise reach a total as NaN and blank the tile that summarises every
    // OTHER row — one bad slot must cost its own row, never the figure.
    expect(slotSeconds({ start_at: "not-a-time", end_at: "2026-09-01T16:00:00Z" })).toBe(0);
    expect(slotSeconds({ start_at: "2026-09-01T16:00:00Z", end_at: "2026-09-01T15:00:00Z" })).toBe(
      0,
    );
  });

  it("reads small durations in their own unit and never rounds ninety minutes to two hours", () => {
    // Seconds are a real unit: time is the only thing Ever Now sells and agents sell blocks measured
    // in them (D31). The board's `timeSold` would render both of the first two as "—" or "2h".
    expect(durationText(45)).toBe("45s");
    expect(durationText(1_800)).toBe("30m");
    expect(durationText(5_400)).toBe("1h 30m");
    expect(durationText(7_200)).toBe("2h");
    expect(durationText(3_600 * 1_500)).toBe("1,500h");
  });
});

describe("the stat tiles", () => {
  it("shows nothing for an account nothing has happened to — that emptiness IS the empty state", () => {
    expect(statTiles(overviewWith())).toEqual([]);
    // The same for a seller who has claimed a handle and listed: a listing is an intention, not an
    // event, and a grid reading "0h · 0 · $0.00" is not a summary of anything.
    expect(statTiles(sellerOverview({ listing: LISTING }))).toEqual([]);
    // The control: one sale on the identical fixture does produce a tile, so the two empties above
    // are verdicts about the data rather than a function that never speaks.
    const sold = statTiles(sellerOverview({ listing: LISTING, sales: [slot({ id: "s1" })] }));
    expect(sold.map((tile) => tile.key)).toEqual(["time-sold"]);
  });

  it("totals time sold and time bought separately, each saying what it counts", () => {
    const tiles = statTiles(
      sellerOverview({
        sales: [
          slot({ id: "s1", start_at: "2026-09-01T15:00:00Z", end_at: "2026-09-01T16:00:00Z" }),
          slot({ id: "s2", start_at: "2026-09-02T09:00:00Z", end_at: "2026-09-02T09:30:00Z" }),
        ],
        purchases: [
          slot({ id: "p1", start_at: "2026-09-03T10:00:00Z", end_at: "2026-09-03T11:00:00Z" }),
        ],
      }),
    );

    expect(tiles.map((tile) => [tile.key, tile.value, tile.note])).toEqual([
      ["time-sold", "1h 30m", "across 2 sales"],
      ["time-bought", "1h", "across 1 purchase"],
    ]);
  });

  // Spec 033 FR-011: a block whose capture was declined is `void` and "is not sold time, a buyer,
  // or GMV anywhere". A buyer with one refused purchase must not read "4h across 4 purchases"
  // beside a row that said "Not paid".
  it("leaves a block nobody paid for out of both time totals and their counts", () => {
    const tiles = statTiles(
      sellerOverview({
        sales: [slot({ id: "s1" }), slot({ id: "s-void", release_state: "void" })],
        purchases: [slot({ id: "p1" }), slot({ id: "p-void", release_state: "void" })],
      }),
    );

    expect(tiles.map((tile) => [tile.key, tile.value, tile.note])).toEqual([
      ["time-sold", "1h", "across 1 sale"],
      ["time-bought", "1h", "across 1 purchase"],
    ]);
    // Only void is left out: a block still settling, refused or refunded was paid for once, and
    // what happened to it afterwards is the activity list's to say.
    const refunded = statTiles(
      sellerOverview({ purchases: [slot({ id: "p2", release_state: "refunded" })] }),
    );
    expect(refunded.find((tile) => tile.key === "time-bought")?.note).toBe("across 1 purchase");
  });

  it("reads today's standing off the best rank, not off the first row the wire happened to send", () => {
    const tiles = statTiles(
      sellerOverview({ claims: [position({ tag: "seo", rank: 4 }), position({ rank: 2 })] }),
    );

    const boards = tiles.find((tile) => tile.key === "boards-today");
    expect(boards?.value).toBe("2");
    // #2, from the SECOND row. The wire's order is the board's, not a ranking of your boards, so
    // reading `claims[0]` would be right only by accident — and wrong here.
    expect(boards?.note).toBe("best standing #2");
  });

  it("never adds minor units of two currencies into one number", () => {
    const tiles = statTiles(
      sellerOverview({
        claims: [
          position({ mine_minor: 2_500 }),
          position({ tag: "seo", mine_minor: 1_000, currency: "EUR" }),
          position({ tag: "go", mine_minor: 500 }),
        ],
      }),
    );

    const spend = tiles.find((tile) => tile.key === "rank-spend-today");
    // $30.00 and 10.00 EUR — grouped, formatted per group, joined. Summing them would produce
    // "$40.00", a figure describing no money that exists.
    expect(spend?.value).toBe("10.00 EUR · $30.00");
  });

  it("counts link clicks only once somebody has clicked", () => {
    const quiet = statTiles(
      sellerOverview({
        profile: profile({
          links: [
            {
              id: "l1",
              kind: "github",
              url: "https://x.test",
              label: null,
              verified: false,
              clicks: 0,
              clicks_7d: 0,
            },
          ],
        }),
      }),
    );
    expect(quiet).toEqual([]);
    // The control: the same link with clicks on it does raise the tile, so the silence above is
    // about the count and not about links being read at all.
    const clicked = statTiles(
      sellerOverview({
        profile: profile({
          links: [
            {
              id: "l1",
              kind: "github",
              url: "https://x.test",
              label: null,
              verified: false,
              clicks: 41,
              clicks_7d: 12,
            },
          ],
        }),
      }),
    );
    expect(clicked.map((tile) => [tile.key, tile.value])).toEqual([["link-clicks", "41"]]);
    // The seven-day figure rides in the note, beside the all-time total it qualifies — and the
    // host in it is the DEPLOYMENT's, not a literal. A literal "through now.ever.co/out" would
    // name a domain this market does not answer on, on now-dev and now-stage too. Asserted
    // against two different configured origins, because a note built from `siteHost()` and a note
    // with the right string typed into it are indistinguishable from one run.
    const noteFor = (origin: string) => {
      process.env.EVER_NOW_WEB_URL = origin;
      return statTiles(
        sellerOverview({
          profile: profile({
            links: [
              {
                id: "l1",
                kind: "github",
                url: "https://x.test",
                label: null,
                verified: false,
                clicks: 41,
                clicks_7d: 12,
              },
            ],
          }),
        }),
      )[0]?.note;
    };
    const configured = process.env.EVER_NOW_WEB_URL;
    try {
      expect(noteFor("https://now.ever.co")).toBe(
        "through now.ever.co/out, all time · 12 in the last 7 days",
      );
      expect(noteFor("https://now-dev.ever.co")).toBe(
        "through now-dev.ever.co/out, all time · 12 in the last 7 days",
      );
    } finally {
      if (configured === undefined) delete process.env.EVER_NOW_WEB_URL;
      else process.env.EVER_NOW_WEB_URL = configured;
    }
  });

  it("keeps the wallet's money out of the tiles — one fact, one number", () => {
    // Earned/available/held come from a different endpoint and are already rendered by the panel
    // that owns them. A tile restating them from a second derivation is how a dashboard starts
    // disagreeing with itself about somebody's money, so no tile here is about the wallet.
    const tiles = statTiles(sellerOverview({ sales: [slot({ id: "s1" })], claims: [position()] }));
    expect(tiles.map((tile) => tile.key)).toEqual([
      "time-sold",
      "boards-today",
      "rank-spend-today",
    ]);
  });
});

describe("recent activity", () => {
  it("merges both sides into one list, newest slot first", () => {
    const rows = recentActivity(
      sellerOverview({
        sales: [
          slot({ id: "s1", start_at: "2026-09-01T15:00:00Z", end_at: "2026-09-01T16:00:00Z" }),
        ],
        purchases: [
          slot({ id: "p1", start_at: "2026-09-05T09:00:00Z", end_at: "2026-09-05T09:30:00Z" }),
          slot({ id: "p2", start_at: "2026-08-20T09:00:00Z", end_at: "2026-08-20T10:00:00Z" }),
        ],
      }),
    );

    // Interleaved by START, not concatenated: a merge that appended one list to the other would
    // put the September sale before the September purchase and stay green on membership alone.
    expect(rows.map((row) => row.key)).toEqual(["bought-p1", "sold-s1", "bought-p2"]);
    expect(rows.map((row) => row.side)).toEqual(["bought", "sold", "bought"]);
  });

  it("names the other party, the duration, the money and the state in the reader's words", () => {
    const rows = recentActivity(
      sellerOverview({
        sales: [
          slot({
            id: "s1",
            settled: true,
            buyer_contact: { email: "sam@example.dev", handle: "sam" },
            amount_minor: 12_500,
            status: "done",
            release_state: "released",
            end_at: "2026-09-01T16:30:00Z",
          }),
        ],
      }),
    );

    expect(rows).toHaveLength(1);
    expect(rows[0]).toMatchObject({
      side: "sold",
      counterparty: "sam",
      duration: "1h 30m",
      amount: "$125.00",
      // Was `"done · released"` — the two stored tokens joined by a dot, which on the ordinary
      // (non-escrow) sale reads "scheduled · none" and says nothing a seller can act on.
      // `lifecycle.ts` names the state instead, and the tokens ride the row's `data-` attributes.
      state: "Released",
      href: "?view=sales",
    });
  });

  it("labels the same booking differently for the side that is reading it", () => {
    // The regression this pins: one neutral word for both sides. An open refusal window is
    // "Waiting on you" to the buyer and "With the buyer" to the seller, and a row that said one
    // of those to the wrong person would be telling them to act, or not to.
    const now = new Date("2026-09-01T17:00:00Z");
    const ended = {
      start_at: "2026-09-01T15:00:00Z",
      end_at: "2026-09-01T16:00:00Z",
      refusal_closes_at: "2026-09-01T18:00:00Z",
    };
    const sold = recentActivity(sellerOverview({ sales: [slot({ id: "s1", ...ended })] }), 8, now);
    const bought = recentActivity(
      sellerOverview({ sales: [], purchases: [slot({ id: "p1", ...ended })] }),
      8,
      now,
    );
    expect(sold[0]?.state).toBe("With the buyer");
    expect(bought[0]?.state).toBe("Waiting on you");
  });

  it("caps the list and keeps the newest end of it", () => {
    const many = Array.from({ length: 12 }, (_, index) =>
      slot({
        id: `s${index}`,
        // Ascending starts, so the LAST fixture is the newest — a cap that sliced the front of the
        // unsorted array would keep exactly the wrong nine.
        start_at: `2026-09-${String(index + 1).padStart(2, "0")}T15:00:00Z`,
        end_at: `2026-09-${String(index + 1).padStart(2, "0")}T16:00:00Z`,
      }),
    );
    const rows = recentActivity(sellerOverview({ sales: many }));

    expect(rows).toHaveLength(8);
    expect(rows[0]?.key).toBe("sold-s11");
    expect(rows[7]?.key).toBe("sold-s4");
  });

  it("says nothing when neither side has a slot", () => {
    expect(recentActivity(sellerOverview())).toEqual([]);
    // The control: one slot on the identical fixture does produce a row.
    expect(recentActivity(sellerOverview({ purchases: [slot({ id: "p1" })] }))).toHaveLength(1);
  });
});

describe("the onboarding checklist", () => {
  it("ticks nothing for a fresh account, and every box is a step the server can see", () => {
    const steps = onboardingSteps(overviewWith());

    expect(steps.map((step) => step.key)).toEqual([
      "handle",
      "listing",
      "profile",
      "links",
      "rank",
    ]);
    expect(steps.every((step) => !step.done)).toBe(true);
    // "Share your page" is the last step and is deliberately NOT here: no payload can observe
    // a share, so it would be a box that can never be ticked. The route says it as a sentence.
    expect(steps.map((step) => step.key)).not.toContain("share");
    // And only the claim step has anywhere to go: the seller panels do not exist before a handle
    // does, so the other four would point at a view that can only answer "claim a handle first" —
    // useless on a checklist whose first box IS claiming one. This is the difference between a
    // dead link and a visible one.
    expect(steps.map((step) => step.href)).toEqual(["?view=claim", null, null, null, null]);
  });

  it("ticks each box off its own evidence", () => {
    const done = onboardingSteps(
      sellerOverview({
        listing: LISTING,
        profile: profile({
          display_name: "Maya Chen",
          links: [
            {
              id: "l1",
              kind: "github",
              url: "https://x.test",
              label: null,
              verified: false,
              clicks: 0,
              clicks_7d: 0,
            },
          ],
        }),
        claims: [position()],
      }),
    );

    expect(done.every((step) => step.done)).toBe(true);
    // The control, one field at a time: an all-true result must come from five separate reads, not
    // from one flag that happens to gate them together.
    for (const [parts, open] of [
      [{ account: { ...ACCOUNT, handle: null } }, "handle"],
      [{ listing: null }, "listing"],
      [{ profile: profile({ links: [] }) }, "profile"],
      [{ claims: [] }, "rank"],
    ] as const) {
      const steps = onboardingSteps(
        sellerOverview({
          listing: LISTING,
          profile: profile({
            display_name: "Maya Chen",
            links: [
              {
                id: "l1",
                kind: "github",
                url: "https://x.test",
                label: null,
                verified: false,
                clicks: 0,
                clicks_7d: 0,
              },
            ],
          }),
          claims: [position()],
          ...parts,
        }),
      );
      expect(steps.filter((step) => !step.done).map((step) => step.key)).toContain(open);
    }
  });

  it("points every step at a control once the handle exists", () => {
    // The control for the assertion above: the same five steps DO carry anchors once the panels
    // they name are on the page — so the nulls up there are about the missing handle, not about a
    // function that never emits an href. The claim step inverts, because its panel is the one
    // that disappears.
    const steps = onboardingSteps(sellerOverview());
    expect(steps.map((step) => step.href)).toEqual([
      null,
      "?view=sell",
      "?view=profile",
      "?view=profile",
      "?view=tags",
    ]);
  });

  it("treats a whitespace-only card as unwritten", () => {
    const steps = onboardingSteps(sellerOverview({ profile: profile({ display_name: "   " }) }));
    expect(steps.find((step) => step.key === "profile")?.done).toBe(false);
    // The control: real text ticks it.
    const written = onboardingSteps(sellerOverview({ profile: profile({ bio: "I write Rust." }) }));
    expect(written.find((step) => step.key === "profile")?.done).toBe(true);
  });
});

/**
 * The dashboard shows one panel at a time, so "which section am I on" is a question about the URL
 * rather than about the payload.
 */
describe("resolveView", () => {
  it("takes the view the URL names", () => {
    for (const view of DASH_VIEWS) {
      expect(resolveView(view)).toBe(view);
    }
  });

  it("falls back to the overview for anything that is not a view", () => {
    expect(resolveView(undefined)).toBe("overview");
    expect(resolveView("")).toBe("overview");
    expect(resolveView("settings")).toBe("overview");
    expect(resolveView("../etc/passwd")).toBe("overview");
    // A repeated parameter arrives as an array. Not a view, and not something to guess between.
    expect(resolveView(["sell", "tags"])).toBe("overview");
  });

  /**
   * The tag hand-off. FIVE doors send a seller here with a tag to claim, under two parameter
   * names, and the form that consumes them lives in the boards panel — so each of them has to
   * SELECT that panel now that the others are not on the page. Getting this wrong would not throw:
   * every one of those links would simply open the overview and look like it lost the tag.
   */
  it("opens the boards view when a tag is handed over, under either parameter name", () => {
    expect(resolveView(undefined, "rust")).toBe("tags");
    expect(resolveView("", "rust")).toBe("tags");
    // An explicit view still wins — `?view=sell&claim_tag=x` means what it says.
    expect(resolveView("sell", "rust")).toBe("sell");
    // An empty or whitespace tag is not a hand-off.
    expect(resolveView(undefined, "")).toBe("overview");
    expect(resolveView(undefined, "   ")).toBe("overview");
    expect(resolveView(undefined, ["a", "b"])).toBe("overview");
  });
});

/**
 * Named views — the half `resolveView` deliberately throws away.
 *
 * `resolveView` is lossy on purpose: it must always name a panel. The loss was user-visible,
 * though — `?view=nosuchview` rendered `#dash-overview` and said nothing, so a typo and a stale
 * bookmark both looked like a working link to the wrong page. `pages-and-ia.md` §IA principles 2
 * rules that every meaningful state has a URL; a URL that silently resolves elsewhere breaks the
 * rule quietly, which is the only way it gets to survive.
 *
 * The pair is asserted together — what was asked for, and what is rendered — because separately
 * either one can look right.
 */
describe("unknownView", () => {
  it("is null for every view the dashboard actually has", () => {
    for (const view of DASH_VIEWS) {
      expect(unknownView(view), view).toBeNull();
    }
  });

  it("names a view the dashboard does not have, so the page can say so", () => {
    expect(unknownView("nosuchview")).toBe("nosuchview");
    expect(unknownView("settings")).toBe("settings");
    expect(unknownView("../etc/passwd")).toBe("../etc/passwd");
    // And the panel it lands on is still the overview — the two answers are complementary, not
    // alternatives, which is why the route renders both.
    expect(resolveView("nosuchview")).toBe("overview");
  });

  it("treats an absent, empty or repeated parameter as no question asked", () => {
    expect(unknownView(undefined)).toBeNull();
    expect(unknownView("")).toBeNull();
    expect(unknownView("   ")).toBeNull();
    // A repeated parameter is not a name — the same discipline `resolveView` applies to it.
    expect(unknownView(["sell", "tags"])).toBeNull();
  });

  /**
   * `claim` is the trap this gap was really about: it is a REAL view, so `unknownView` must stay
   * silent about it, and the route decides applicability from the account instead. A helper that
   * flagged it here would have put "no such view" in front of a URL the dashboard's own onboarding
   * checklist hands out.
   */
  it("says nothing about claim, which is real and gated on the account", () => {
    expect(unknownView("claim")).toBeNull();
    expect(resolveView("claim")).toBe("claim");
  });
});

describe("viewNeedsHandle", () => {
  it("gates exactly the seller's five views", () => {
    expect(DASH_VIEWS.filter(viewNeedsHandle)).toEqual([
      "sell",
      "tags",
      "profile",
      "sales",
      "wallet",
    ]);
  });

  it("lets every account reach the views that do not need one", () => {
    // Bidding needs no handle, and neither does reading your own purchases or your overview.
    for (const view of ["overview", "purchases", "bids", "claim"] as const) {
      expect(viewNeedsHandle(view), view).toBe(false);
    }
  });
});

/**
 * The sidebar and the route must agree about what the views ARE.
 *
 * They are two lists in two files that cannot import each other's direction: `shell/nav.ts` is a
 * pure function of the URL (the shell has no overview payload to ask), and this module is the
 * route's own vocabulary. A view added to one and not the other is silent — a sidebar entry that
 * opens the overview, or a panel with no way to reach it — so the agreement is asserted here
 * rather than left to whoever edits next.
 */
describe("the sidebar and the views agree", () => {
  it("gives every sidebar entry a view that exists, and every view an entry", () => {
    const rail = navItems("/dashboard", "");
    const railViews = rail
      .filter((item) => item.href.startsWith("/dashboard?view="))
      .map((item) => item.href.slice("/dashboard?view=".length));
    // Overview is the bare `/dashboard` entry, so it carries no `?view=`.
    expect(rail[0]?.href).toBe("/dashboard");
    // Settings is a page rather than a view, and is the only entry that leaves /dashboard.
    expect(rail.filter((item) => item.href === "/dashboard/settings")).toHaveLength(1);

    for (const view of railViews) {
      expect(DASH_VIEWS, `sidebar names ${view}`).toContain(view);
    }
    // …and the other direction, minus `claim`: it is deliberately not on the rail, because it is
    // the panel that disappears the moment a handle exists.
    const reachable = new Set(["overview", ...railViews]);
    for (const view of DASH_VIEWS) {
      if (view === "claim") continue;
      expect(reachable, `${view} has a sidebar entry`).toContain(view);
    }
  });
});

/**
 * The counterparty seam: a purchase's counterparty is a SELLER (a handle, `/{handle}` is a real
 * page); a sale's counterparty is a BUYER (an account id, `/{ULID}` is a 404).
 *
 * The dashboard linked both. Every seller who had ever sold anything therefore had a dead link in
 * Recent activity, under a 26-character ULID printed where a name goes. These pin the shape test
 * rather than the side of the trade, because the shape is what `/{name}` will actually resolve.
 */
describe("counterparty", () => {
  const ULID = "01M1HRN2QZSQ18E0VH743RQV43";

  it("links a handle and refuses an account id", () => {
    expect(counterpartyHref("maya")).toBe("/@maya");
    expect(counterpartyHref("tomas-haddad-2")).toBe("/@tomas-haddad-2");
    // The control beside the absence: the id fails BOTH halves of the handle shape (uppercase,
    // and 26 characters against a 30-character ceiling it happens to pass) — it is the case
    // absence is being asserted for, and the two lines above prove the predicate can say yes.
    expect(counterpartyHref(ULID)).toBeNull();
  });

  it("names the role when there is no page to name", () => {
    expect(counterpartyName("maya", "bought")).toBe("maya");
    expect(counterpartyName(ULID, "sold")).toBe("a buyer");
    expect(counterpartyName(ULID, "bought")).toBe("a seller");
  });

  /**
   * **D86 reversed this test, and that is the point of writing it out.**
   *
   * It does not assert that the activity row "keeps the id on the row so nothing is hidden from a
   * machine" — the buyer's raw account ULID — on the argument that hiding it from the markup would
   * lose the seller their only handle on the trade. D86 consequence 1 rules
   * the opposite: an internal identifier shown to a user is a leak "whatever else is displayed
   * beside it", and the seller's real handle on the trade is the contact they are given AT
   * SETTLEMENT, which is a better one.
   *
   * So the ULID is now absent from the wire entirely, and the counterparty on a sale is the
   * buyer's handle once there is one to show.
   */
  it("names a sale's buyer by their handle once settled, and never by an id", () => {
    const settled = recentActivity(
      sellerOverview({
        sales: [
          slot({
            id: "s1",
            settled: true,
            buyer_contact: { email: "sam@example.dev", handle: "sam" },
          }),
        ],
      }),
    );
    expect(settled[0]?.counterparty).toBe("sam");
    expect(settled[0]?.counterparty).not.toBe(ULID);
  });

  /**
   * **The control for the test above**, and the case D86 consequence 6 calls the common one: a
   * buyer with no handle, and a sale that has not settled. Both must render the ROLE, and neither
   * may fall back to an identifier — the row carries none to fall back to.
   */
  it("names the role when a sale has no handle to show, settled or not", () => {
    const unsettled = recentActivity(sellerOverview({ sales: [slot({ id: "s1" })] }));
    expect(unsettled[0]?.counterparty).toBe("");
    expect(counterpartyName(unsettled[0]?.counterparty ?? "", "sold")).toBe("a buyer");

    const noHandle = recentActivity(
      sellerOverview({
        sales: [
          slot({
            id: "s2",
            settled: true,
            buyer_contact: { email: "sam@example.dev", handle: null },
          }),
        ],
      }),
    );
    expect(noHandle[0]?.counterparty).toBe("");
    expect(counterpartyName(noHandle[0]?.counterparty ?? "", "sold")).toBe("a buyer");
  });
});

/**
 * The pause control (D43, review A7). Four states, and the one that matters is the third.
 */
describe("pauseControl", () => {
  it("offers the pause when the seller is selling", () => {
    expect(pauseControl({ mode: "buy_now" })).toEqual({
      paused: false,
      label: "Pause selling",
      posts: "true",
      pending: null,
    });
  });

  it("offers the resume when the pause has landed, and explains nothing", () => {
    expect(pauseControl({ mode: "paused", paused: true })).toEqual({
      paused: true,
      label: "Resume selling",
      posts: "false",
      pending: null,
    });
  });

  /**
   * 🔴 The state the helper exists for. D43.1: a pause may not cancel a live auction with
   * standing bids, so mid-round the mode is still `auction` while the intention is `paused`.
   * Keyed on the mode alone — which is what the panel did — the button read "Pause selling" over
   * a payload posting `paused=true` again: a control that had been pressed, did something, and
   * looked untouched.
   */
  it("mid-round: offers the resume, and says WHEN the pause lands", () => {
    const control = pauseControl({ mode: "auction", paused: true });

    expect(control.paused).toBe(true);
    expect(control.label).toBe("Resume selling");
    expect(control.posts).toBe("false");
    expect(control.pending).toMatch(/takes effect when the current auction closes/);
  });

  /**
   * The control for that one: the same open round with nobody pausing says nothing. Without it,
   * a `pending` string returned unconditionally would pass the test above and every seller with a
   * live auction would be told their listing was ending.
   */
  it("says nothing about pausing on an auction nobody paused — the control", () => {
    const control = pauseControl({ mode: "auction", paused: false });

    expect(control.pending).toBeNull();
    expect(control.label).toBe("Pause selling");
    expect(control.posts).toBe("true");
  });

  /**
   * An older payload with no flag at all still drives the button from the mode — degrading to
   * "not pausing" rather than to `undefined` rendered at a reader.
   */
  it("falls back to the mode when the payload carries no flag", () => {
    expect(pauseControl({ mode: "paused" }).paused).toBe(true);
    expect(pauseControl({ mode: "auction" }).paused).toBe(false);
  });
});

/**
 * The booking-state vocabulary (`dashboard/slot-state.ts`).
 *
 * Three surfaces render one of these — the overview's activity list, the sales panel and the
 * purchases panel — and none of the three prints `p_auction.slot`'s two enum columns joined
 * with a middle dot. "scheduled · none" is not a sentence anybody outside this repository can
 * read: `none` in particular does not mean "nothing happened", it means the sale had no hold on
 * it and the seller was paid at the sale, which is the single fact a seller most wants from a row.
 */
describe("slotStateText", () => {
  it("says what happened to the time and then to the money", () => {
    expect(slotStateText({ status: "done", release_state: "released" }, "sold")).toBe(
      "Delivered · payment released",
    );
    expect(slotStateText({ status: "scheduled", release_state: "pending" }, "bought")).toBe(
      "Booked · waiting on your confirmation",
    );
    expect(slotStateText({ status: "running", release_state: "none" }, "sold")).toBe(
      "Happening now · paid at the sale",
    );
    // `moved` is a rescheduling, not a cancellation, and the word has to say so.
    expect(slotStateText({ status: "moved", release_state: "pending" }, "sold")).toBe(
      "Rescheduled · payment held until release",
    );
  });

  /** The same row is two different facts depending on which side is reading it. */
  it("reads the same state from each side", () => {
    const refunded = { status: "done", release_state: "refunded" };
    expect(slotStateText(refunded, "sold")).toBe("Delivered · refunded to the buyer");
    expect(slotStateText(refunded, "bought")).toBe("Delivered · refunded to you");
    // Spec 033: a declined capture's block, which must not fall back to the raw pair.
    const unpaid = { status: "scheduled", release_state: "void" };
    expect(slotStateText(unpaid, "sold")).toBe(
      "Booked · not paid: the buyer's payment was declined",
    );
    expect(slotStateText(unpaid, "bought")).toBe("Booked · not paid: your payment was declined");
  });

  /**
   * A state this module has never been taught falls back to the raw pair, and that is deliberate:
   * an unrecognised value in front of a reader is a bug somebody will report, while a friendly
   * guess over an unrecognised value is the same bug with nobody to report it.
   */
  it("shows an unknown state rather than inventing a friendly one", () => {
    expect(slotStateText({ status: "abandoned", release_state: "pending" }, "sold")).toBe(
      "abandoned · pending",
    );
    expect(slotStateText({ status: "done", release_state: "clawed_back" }, "bought")).toBe(
      "done · clawed_back",
    );
    // The control: a pair it DOES know is translated, so the fallback above is about the value
    // and not about the function having stopped translating anything.
    expect(slotStateText({ status: "done", release_state: "released" }, "bought")).toBe(
      "Delivered · released to the seller",
    );
  });
});

describe("statTiles: D10's counted board hours", () => {
  it("says nothing when the cap did not bite", () => {
    // The control, and the ordinary case. A seller with a spread of clients loses nothing, and a
    // tile reading "120h of 120h count" on every dashboard would teach every seller to skip the
    // line — including the one day it says something.
    const tiles = statTiles(
      overviewWith({
        board_hours: {
          delivered_seconds: 432_000,
          counted_seconds: 432_000,
          withheld_seconds: 0,
          capped: false,
          // The control: no linked sale, so this rule withheld nothing.
          excluded_seconds: 0,
          definition: "board-hours/1",
          earned_counted_minor: 0,
          earned_excluded_minor: 0,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    );
    expect(tiles.map((tile) => tile.key)).not.toContain("board-hours-counted");
  });

  it("tells the seller what counts, what does not, and that nothing was taken", () => {
    const tiles = statTiles(
      overviewWith({
        board_hours: {
          delivered_seconds: 432_000,
          counted_seconds: 144_000,
          withheld_seconds: 288_000,
          capped: true,
          // The control: no linked sale, so this rule withheld nothing.
          excluded_seconds: 0,
          definition: "board-hours/1",
          earned_counted_minor: 0,
          earned_excluded_minor: 0,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    );
    const tile = tiles.find((row) => row.key === "board-hours-counted");
    expect(tile).toBeDefined();
    expect(tile?.value).toBe(durationText(144_000));
    // And zero reads as a statement, not as a rounding artefact: `durationText(0)` is "0m".
    const none = statTiles(
      overviewWith({
        board_hours: {
          delivered_seconds: 3_600,
          counted_seconds: 0,
          withheld_seconds: 3_600,
          capped: true,
          // The control: no linked sale, so this rule withheld nothing.
          excluded_seconds: 0,
          definition: "board-hours/1",
          earned_counted_minor: 0,
          earned_excluded_minor: 0,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    ).find((row) => row.key === "board-hours-counted");
    expect(none?.value).toBe("none");
    expect(tile?.note).toContain(`of ${durationText(432_000)} delivered`);
    expect(tile?.note).toContain(`${durationText(288_000)} is not counted`);
    // FR-041 is the reason the last two sentences exist. The first reading of a smaller number is
    // that something was taken away, and nothing was — so the tile says what is unchanged, and
    // what the seller can actually do, before a support ticket asks it as an accusation.
    // 🔑 "MONEY and your fees", not "earnings". Reassuring with the very word the board
    // column uses would be a dodge once money, not only hours, is withheld. What is unchanged is
    // the money; the wallet is where it is real.
    expect(tile?.note).toContain("money and your fees are unchanged");
    expect(tile?.note).toContain("your wallet shows every cent");
    expect(tile?.note).toContain("selling to more buyers");
    // FR-042: the definition travels with the figure, so the standing can be regenerated and
    // argued against rather than merely observed.
    expect(tile?.note).toContain("board-hours/1");
  });

  it("tells the seller about a sale to their own account, which the cap never sees", () => {
    // 🔴 The case FR-041 names, and the one the dashboard could not reach.
    //
    // A linked sale is dropped BEFORE the cap runs, so a seller whose every sale went to their own
    // second account hands the cap an empty list: delivered 0, counted 0, withheld 0, `capped`
    // false. The tile was gated on `capped`, so the person the rule is about — the only person
    // FR-041 requires be told — was the one person told nothing, while the board showed their full
    // hours and ranked them on zero.
    const tile = statTiles(
      overviewWith({
        board_hours: {
          // What the cap was handed, which is nothing: every row was excluded upstream.
          delivered_seconds: 0,
          counted_seconds: 0,
          withheld_seconds: 0,
          capped: false,
          excluded_seconds: 14_400,
          definition: "board-hours/1",
          earned_counted_minor: 0,
          earned_excluded_minor: 0,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    ).find((row) => row.key === "board-hours-counted");
    expect(tile).toBeDefined();
    expect(tile?.value).toBe("none");
    // The headline is what they DELIVERED, which is the excluded time plus whatever survived —
    // not the cap's post-filter input, which here is zero and would read as "of 0m delivered".
    expect(tile?.note).toContain(`of ${durationText(14_400)} delivered`);
    expect(tile?.note).toContain("an account this market records as your own");
    // The cap's clause must NOT appear: it did not run, its figure is zero, and printing its
    // arithmetic would attribute the withholding to the gentler of the two rules.
    expect(tile?.note).not.toContain("at most half");
    // What FR-041 keeps canonical is still said, and the definition still travels.
    // 🔑 "MONEY and your fees", not "earnings". Reassuring with the very word the board
    // column uses would be a dodge once money, not only hours, is withheld. What is unchanged is
    // the money; the wallet is where it is real.
    expect(tile?.note).toContain("money and your fees are unchanged");
    expect(tile?.note).toContain("your wallet shows every cent");
    expect(tile?.note).toContain("board-hours/1");
  });

  it("says both things when both rules bit", () => {
    // The cap trimmed what was left AFTER an exclusion. Two accusations, two sentences, one tile —
    // and the delivered headline is the whole of what the seller delivered, not either fragment.
    const tile = statTiles(
      overviewWith({
        board_hours: {
          delivered_seconds: 10_800,
          counted_seconds: 7_200,
          withheld_seconds: 3_600,
          capped: true,
          excluded_seconds: 3_600,
          definition: "board-hours/1",
          earned_counted_minor: 0,
          earned_excluded_minor: 0,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    ).find((row) => row.key === "board-hours-counted");
    expect(tile?.note).toContain(`of ${durationText(14_400)} delivered`);
    expect(tile?.note).toContain("an account this market records as your own");
    expect(tile?.note).toContain("at most half");
    expect(tile?.note).toContain(`${durationText(3_600)} is not counted`);
  });

  it("says nothing for an account that has no board standing to cap", () => {
    // `null`, not a zeroed record: no handle means no market, which is a different statement from
    // a market that counted zero hours. A tile here would invent a cap on somebody who has never
    // sold anything.
    expect(statTiles(overviewWith({ board_hours: null })).map((tile) => tile.key)).not.toContain(
      "board-hours-counted",
    );
  });
});

describe("statTiles: FR-041's money half, on the same tile", () => {
  it("names the withheld earnings in the same breath as the withheld hours", () => {
    // 🔑 ONE tile, not two. FR-041 withholds four credit types for ONE act — a sale bought from
    // your own account — and a second tile would read as a second accusation. This file's own rule
    // is also explicit that the wallet's money is deliberately not restated on the dashboard,
    // because a second derivation of somebody's money is how a page starts contradicting itself.
    const tile = statTiles(
      overviewWith({
        board_hours: {
          delivered_seconds: 0,
          counted_seconds: 0,
          withheld_seconds: 0,
          capped: false,
          excluded_seconds: 14_400,
          definition: "board-hours/1",
          earned_counted_minor: 0,
          earned_excluded_minor: 416_000,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    ).find((row) => row.key === "board-hours-counted");
    expect(tile).toBeDefined();
    expect(tile?.note).toContain("an account this market records as your own");
    expect(tile?.note).toContain("of your earnings");
    expect(tile?.note).toContain("$4,160.00");
    // Both terms in ONE sentence, comma-paired — not the money bolted onto the end of the hours.
    expect(tile?.note).toContain(
      `${durationText(14_400)} of that, and $4,160.00 of your earnings,`,
    );
    // The hours WERE withheld here, so the sentence explaining a money-only withholding must not
    // appear: telling this seller their delivered time is untouched would be false.
    expect(tile?.note).not.toContain("Your delivered time is untouched");
    // Both definitions travel, because two rules ran and a standing has to be regenerable.
    expect(tile?.note).toContain("board-hours/1");
    expect(tile?.note).toContain("board-earned/1");
    // And what is NOT in dispute is said in the word that is true: the money.
    expect(tile?.note).toContain("money and your fees are unchanged");
  });

  it("says nothing about earnings when only the hours were withheld", () => {
    // The control. A cap is not an accusation and takes no money with it, so a capped-only seller
    // must not read a sentence about their earnings being withheld — and the second definition
    // must not appear either, because the second rule did not run.
    const tile = statTiles(
      overviewWith({
        board_hours: {
          delivered_seconds: 432_000,
          counted_seconds: 144_000,
          withheld_seconds: 288_000,
          capped: true,
          excluded_seconds: 0,
          definition: "board-hours/1",
          earned_counted_minor: 500_000,
          earned_excluded_minor: 0,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    ).find((row) => row.key === "board-hours-counted");
    expect(tile?.note).not.toContain("of your earnings");
    expect(tile?.note).not.toContain("board-earned/1");
    expect(tile?.note).toContain("at most half");
  });

  /**
   * 🔴 **Money withheld, not one second withheld — and this page must say so.**
   *
   * A tile gated on `capped || excluded_seconds > 0`, with the money clause nested one
   * level deeper still, inside the hours clause. So the seller whose hours were untouched read no
   * sentence, while their public board row rendered the withholding for everybody else.
   *
   * That combination is not a corner: it is what the two sale sets differing MEANS. The per-buyer
   * hours read counts delivered blocks and drops refunded ones, and a settle credit survives both
   * a refund and a sale not yet delivered — so a linked sale can sit in the money figure with no
   * row in the hours figure at all. The union the API hands to the linkage read exists only to
   * catch that buyer; this page then dropped the answer on the floor.
   *
   * It is the same failure the tile's own comment already records once: *"the person the rule is
   * about was the only person this page did not tell."*
   */
  it("tells a seller whose MONEY alone was withheld, with no hours withheld anywhere", () => {
    const tile = statTiles(
      overviewWith({
        board_hours: {
          delivered_seconds: 7_200,
          counted_seconds: 7_200,
          withheld_seconds: 0,
          capped: false,
          excluded_seconds: 0,
          definition: "board-hours/1",
          earned_counted_minor: 18_000,
          earned_excluded_minor: 18_000,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    ).find((row) => row.key === "board-hours-counted");
    expect(tile, "the tile must render at all — it did not, which is the whole bug").toBeDefined();
    expect(tile?.note).toContain("$180.00 of your earnings was bought from an account");
    // No phantom hours clause: nothing was withheld there, and a "0m of that" would be the
    // accusation-shaped zero this file refuses everywhere else.
    expect(tile?.note).not.toContain(`${durationText(0)} of that`);
    expect(tile?.note).not.toContain("at most half");
    // The sentence that stops a seller concluding the money figure is a bug because the hours
    // figure is whole.
    expect(tile?.note).toContain("counted over different sales");
    // The version of the rule that actually ran, and only it.
    expect(tile?.note).toContain("board-earned/1");
    expect(tile?.note).toContain("money and your fees are unchanged");
  });

  /**
   * The definition stamp names the rules whose FIGURES the note states — no more.
   *
   * `· board-earned/1` is not appended whenever money is withheld, independently of whether
   * the money sentence rendered at all. With the tile open on `capped` and the money clause
   * unreachable, the note would cite a version for a rule it never mentioned: a stamp with nothing
   * stamped.
   */
  it("cites the earned definition only when it states an earned figure", () => {
    const capped = statTiles(
      overviewWith({
        board_hours: {
          delivered_seconds: 432_000,
          counted_seconds: 144_000,
          withheld_seconds: 288_000,
          capped: true,
          excluded_seconds: 0,
          definition: "board-hours/1",
          earned_counted_minor: 482_000,
          earned_excluded_minor: 18_000,
          earned_unattributed_minor: 0,
          earned_definition: "board-earned/1",
        },
      }),
    ).find((row) => row.key === "board-hours-counted");
    // Both rules ran here, so both are cited AND both figures are stated — the stamp and the
    // sentence agree, which is the property that was broken.
    expect(capped?.note).toContain("$180.00 of your earnings");
    expect(capped?.note).toContain("at most half");
    expect(capped?.note).toContain("board-hours/1 · board-earned/1");
  });
});

// SPDX-License-Identifier: Apache-2.0
/**
 * The overview's summary halves: the stat tiles, the recent-activity list, the view vocabulary,
 * and the onboarding checklist that stands in for all of them on an account nothing has happened
 * to yet.
 *
 * This file builds no "section nav": the dashboard shows one
 * panel at a time and the SHELL's sidebar switches between them (`shell/nav.ts`). What is left
 * here is the vocabulary both sides share — which views exist, which need a handle, and how a URL
 * names one.
 *
 * Pure functions over the SAME `/v1/my/overview` payload the panels below render, for the reason
 * the page's property 1 exists: a summary computed from a second fetch is a summary of a second
 * moment, and a dashboard that disagrees with itself half a screen apart is worse than one that
 * summarises nothing. Nothing here fetches, and nothing here needs a database to test.
 *
 * Three rules the whole file is built on, each of which is a ruling rather than a preference:
 *
 *  1. **A tile is a fact that HAPPENED.** Zero is not a fact about you — it is the absence of one,
 *     and an account whose every figure is zero is not a dashboard with zeroes in it, it is a new
 *     account. That is what the checklist is for, so `statTiles` returning `[]` IS the empty state
 *     and the route needs no second predicate to find it. (`/stats` renders its zeroes for the
 *     opposite reason: day 0 of a marketplace being mostly zeroes is that page's whole claim.)
 *  2. **Minor units are never added across currencies.** Every money total here groups by currency
 *     first and formats each group separately, because 100 cents plus 100 pence is 200 of nothing.
 *     Only USD exists today (D72 — no conversion anywhere), which is exactly why the guard has to
 *     be in the code rather than in the reader's head.
 *  3. **The activity list is ordered by the only clock on the wire.** `SlotSummary` carries no
 *     `created_at`; a slot's own window is the only timestamp it has, and it is the one the API
 *     already sorts both lists by (`ORDER BY start_at DESC` in the auction store). So the merge is
 *     by slot start, descending, and the heading says so. An ordering the data cannot support
 *     would be a lie told by the sort itself.
 */

import { moneyMinor, slotRange } from "../market/view";
import type { BoughtHours } from "../pools/hours";
import { HANDLE } from "../reserved";
import type { ListingView, Overview, SlotSummary } from "../server/my";
import { profilePath, siteHost } from "../site-origin";
import { type Side, slotState } from "./lifecycle";

/**
 * The other party's PUBLIC PAGE, when they have one — and `null` when they do not.
 *
 * A purchase's counterparty is a seller, and a seller is a handle: `/{handle}` is a real page.
 * A sale's counterparty is a BUYER, and a buyer is an account id — `my.ts`'s identity seam says
 * so in as many words ("an authed buyer bids as their ULID"). Linking one produced a 404 on the
 * signed-in dashboard for every seller who had ever sold anything, and printed a 26-character
 * ULID where a name goes.
 *
 * The shape is the arbiter rather than the side of the trade: `HANDLE` is the same regex the
 * root namespace is policed with (`reserved.ts`), so this cannot drift from what `/@{name}` will
 * actually resolve. A ULID is uppercase and 26 long; it fails that test on both counts.
 */
export function counterpartyHref(counterparty: string): string | null {
  return HANDLE.test(counterparty) ? profilePath(counterparty) : null;
}

/**
 * What to CALL a counterparty with no page: "a buyer", not their account id.
 *
 * The id is not a name — it is not the buyer's name, it is not one they chose, and it is not one
 * they have shown anybody. Buyers on Ever Now are anonymous by design (the market page shows bids
 * without bidders), so the honest rendering of "who bought this" is the role. The id itself stays
 * in the markup as a `data-` attribute: nothing is hidden from a machine, only from a column that
 * was pretending it held a name.
 */
export function counterpartyName(counterparty: string, side: "sold" | "bought"): string {
  if (HANDLE.test(counterparty)) return counterparty;
  return side === "sold" ? "a buyer" : "a seller";
}

/** One figure on the overview: what it is, what it says, and why that number is what it is. */
export type StatTile = {
  /** Stable per-figure key — the render key and the e2e's selector. */
  readonly key: string;
  readonly label: string;
  readonly value: string;
  /** The sentence under the figure: what it counts, so the number cannot be read as another. */
  readonly note: string;
};

/** One row of recent activity — structured, because the row renders a link, not a sentence. */
export type ActivityRow = {
  readonly key: string;
  /** Which side of the trade this account was on. */
  readonly side: "sold" | "bought";
  /** The other party: the buyer of a sale, the seller of a purchase. */
  readonly counterparty: string;
  /** How much time changed hands, e.g. `1h 30m`. */
  readonly duration: string;
  /** The slot window, UTC — the same rendering the panels use. */
  readonly when: string;
  readonly amount: string;
  /**
   * What the booking IS, in the words of the account reading it (`lifecycle.ts`).
   *
   * Not `` `${slot.status} · ${slot.release_state}` `` — the two stored tokens joined by a dot,
   * which would have the overview's activity list read "scheduled · none" beside somebody's money.
   * `status` never moves off the literal `'scheduled'` in production and `release_state` is
   * `"none"` on the ordinary lane, so the pair is two constants dressed as a state. The tokens
   * are on the row's `data-` attributes at the render site; what shows is the state.
   */
  readonly state: string;
  /** The view holding the panel that owns this row — `?view=<key>`, via `viewHref`. */
  readonly href: string;
};

/** One box on the onboarding checklist: what to do, whether it is done, and where. */
export type ChecklistStep = {
  readonly key: string;
  readonly text: string;
  readonly done: boolean;
  /**
   * The view holding the control that does this step, or `null` when that control is not on the
   * page yet.
   *
   * The seller panels exist only once a handle does (my.rs), so before then four of these five
   * steps have nowhere useful to point. When these were fragments the danger was a link that
   * looked like it worked and went nowhere (a fragment with no target still sets `location.hash`);
   * now it would be a link to a view that can only answer "claim a handle first" — which is a true
   * sentence and a useless one on a checklist whose FIRST box is to claim a handle. So the rule is
   * unchanged: a step you cannot do yet carries no link at all.
   */
  readonly href: string | null;
  /** The link's text — a verb, matching the attention strip's stance on links. */
  readonly cta: string;
};

/**
 * Every view the dashboard can show, in the order the sidebar lists them.
 *
 * The dashboard is not one long page of panels with a row of fragment links above it: a
 * long scroll reads badly, and the blocks work better as separate mini-pages linked from the
 * sidebar. So a view IS a panel, one at a time, and the
 * shell's sidebar (`shell/nav.ts`, the `account` section) is how you move between them.
 *
 * The selection travels as `?view=` — a QUERY, not a fragment, and that is the whole mechanism
 * rather than a style choice. A fragment is never sent to the server, so a
 * `#dash-sell` deep link would render the overview and swap to the listing after hydration: a
 * flash on every load, and the wrong panel entirely on a page whose script never runs. `?view=`
 * is decided before the first byte, exactly like the tag prefill this page already reads off
 * `location.query`.
 *
 * `claim` is deliberately last and deliberately absent from the sidebar: it is the panel that
 * DISAPPEARS once a handle exists, so it is reached from the overview's checklist and the
 * attention strip rather than from a rail entry that would vanish under the reader.
 */
export const DASH_VIEWS = [
  "overview",
  "sell",
  "tags",
  "profile",
  "sales",
  "wallet",
  "purchases",
  "bids",
  // The operator's credential desk. It is an ACCOUNT view rather than a seller one on purpose: an
  // operator issues a key to let an agent BUY, and buying needs no handle. Gating it behind a
  // claimed handle would have hidden the door from exactly the person the credential exists for.
  "developers",
  "claim",
] as const;

export type DashView = (typeof DASH_VIEWS)[number];

/**
 * The views that exist only for a seller who has claimed a handle (my.rs gates the whole seller
 * half of the overview payload on one).
 *
 * The sidebar lists them for everyone, which is the one place it cannot follow a
 * "list only what exists" rule: `navItems` is a pure function of the URL and the shell has no
 * overview to ask. So the honesty moves here — the route renders a panel saying a handle comes
 * first, and links to the claim form. That is a real answer to the question the reader asked;
 * bouncing them silently back to the overview would be a link that returns you to the page you
 * clicked it on, which is the same lie a fragment with no target tells.
 */
const SELLER_VIEWS: ReadonlySet<string> = new Set(["sell", "tags", "profile", "sales", "wallet"]);

/** Whether this view needs a claimed handle before it has anything to render. */
export function viewNeedsHandle(view: DashView): boolean {
  return SELLER_VIEWS.has(view);
}

/** How many activity rows the overview shows before it stops being an overview. */
const ACTIVITY_ROWS = 8;

/**
 * A slot's length in whole seconds, or `0` when the pair is unusable.
 *
 * `Date.parse` rather than the slicing every DISPLAY helper uses: this is arithmetic between two
 * instants, not formatting, and RFC3339-with-`Z` parses to an exact epoch millisecond with no
 * locale or timezone in the answer. A malformed or inverted pair contributes nothing rather than
 * poisoning a total with `NaN` — one bad row must not blank the tile that summarises the rest.
 */
/** Whether anybody paid for this block: every release state but `void` (its capture declined). */
export function paidFor(slot: Pick<SlotSummary, "release_state">): boolean {
  return slot.release_state !== "void";
}

export function slotSeconds(
  slot: Pick<SlotSummary, "start_at" | "end_at"> & { readonly pool?: BoughtHours | null },
): number {
  // Hours used over weeks are the hours bought, never the weeks they can be used in.
  if (slot.pool) return slot.pool.minutes_total * 60;
  const start = Date.parse(slot.start_at);
  const end = Date.parse(slot.end_at);
  if (Number.isNaN(start) || Number.isNaN(end) || end <= start) return 0;
  return Math.round((end - start) / 1000);
}

/**
 * A duration a person reads. Hours are the largest unit on purpose.
 *
 * Seconds are a real unit here — time is the only thing Ever Now sells and agents sell blocks measured
 * in them (D31: nanoseconds through years) — so the small end is not rounded away. The large end
 * stops at hours because the ladder already means "1 day" as eight WORKING hours: a total rendered
 * as "8d" would make a reader ask which day it meant, and the answer differs by a factor of three.
 *
 * Deliberately not `board-format.ts`'s `timeSold`, which rounds to whole hours. Rounding is right
 * where a column compares sellers by magnitude; it is wrong where the number is your own total and
 * ninety minutes must not read as two hours.
 */
export function durationText(seconds: number): string {
  if (seconds <= 0) return "0m";
  if (seconds < 60) return `${seconds}s`;
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes}m`;
  const hours = Math.floor(minutes / 60);
  const rest = minutes % 60;
  const whole = hours.toLocaleString("en-US");
  return rest === 0 ? `${whole}h` : `${whole}h ${rest}m`;
}

/**
 * Money totals, grouped by currency and formatted per group — never one integer.
 *
 * Sorted by currency code so two renders of the same data read the same way; the common case is a
 * single group, and the sort exists for the day it is not.
 */
function totalByCurrency(rows: readonly { minor: number; currency: string }[]): string {
  const totals = new Map<string, number>();
  for (const row of rows) {
    totals.set(row.currency, (totals.get(row.currency) ?? 0) + row.minor);
  }
  return [...totals.entries()]
    .sort(([left], [right]) => (left < right ? -1 : left > right ? 1 : 0))
    .map(([currency, minor]) => moneyMinor(minor, currency))
    .join(" · ");
}

/** English plural for the counted nouns below — one place, so no note can disagree with another. */
function count(n: number, singular: string): string {
  return `${n.toLocaleString("en-US")} ${n === 1 ? singular : `${singular}s`}`;
}

/**
 * The overview's figures, in the order they tell the story: what you sold, what you bought, where
 * you stand today, what that standing cost, and who is clicking through.
 *
 * A tile is present only when its figure is non-zero (rule 1 above), so an empty result means
 * nothing has happened on this account yet — which is the condition the route branches on to show
 * the checklist instead.
 *
 * The wallet's money is deliberately NOT here. Earned, available and held come from a different
 * endpoint, are already rendered by the panel that owns them, and a tile restating them from a
 * different derivation would be a second number for one fact — which is how a dashboard starts
 * contradicting itself about somebody's money.
 */
export function statTiles(overview: Overview): StatTile[] {
  const tiles: StatTile[] = [];

  // A voided block — its capture was declined, nothing was paid — "is not sold time, a buyer, or
  // GMV anywhere" (spec 033 FR-011). Its row stays in the activity list, saying "Not paid"; it
  // is left out of the time totals and their counts below.
  const sales = (overview.sales ?? []).filter(paidFor);
  const sold = sales.reduce((total, slot) => total + slotSeconds(slot), 0);
  if (sold > 0) {
    tiles.push({
      key: "time-sold",
      label: "Time sold",
      value: durationText(sold),
      note: `across ${count(sales.length, "sale")}`,
    });
  }

  // D10's cap, told to the person it is about (FR-041). Its own tile rather than a note on the
  // one above, because the two answer different questions — "how much have I sold" is a fact
  // about the seller's work and "how much of it carries board weight" is a fact about how
  // concentrated it is — and because a figure buried in another tile's subtitle is one a seller
  // can miss while wondering why their standing is lower than their hours.
  //
  // Only when one of the two rules BIT. Printing "120h of 120h count" on every dashboard would
  // teach every seller to ignore the line, including the one day it says something.
  //
  // 🔴 `capped` alone is the wrong trigger, and it fails in the one case FR-041 is written for.
  // A linked sale — one bought from an account this market records as the seller's own — is
  // dropped BEFORE the cap runs, so a seller whose every sale was to themselves hands the cap an
  // empty list: `capped` false, `withheld_seconds` zero, and a standing of nothing. The person the
  // rule is about would be the only person this page did not tell.
  const hours = overview.board_hours;
  const excluded = hours?.excluded_seconds ?? 0;
  // FR-041's money half, read here so the sentence below can name it in the same breath as the
  // hours. Zero for every seller the rule did not touch, which is nearly all of them.
  const earnedExcluded = hours?.earned_excluded_minor ?? 0;
  // 🔴 …and `capped || excluded > 0` is STILL the wrong trigger, for the same reason written
  // above it. FR-041 withholds hours and money over DIFFERENT SALE SETS: the per-buyer hours read
  // counts delivered blocks and drops refunded ones, while a settle credit survives both a refund
  // and a sale that has not been delivered yet. So a seller can have money withheld with not one
  // second withheld, and a trigger on hours alone would leave this page saying nothing to them.
  if (hours && (hours.capped || excluded > 0 || earnedExcluded > 0)) {
    // What the seller DELIVERED, which the cap's own `delivered_seconds` is not: the exclusion
    // happens upstream of it, so that field is what SURVIVED the filter. A tile headed
    // "of 0m delivered" for a seller who delivered four hours would be false on its face.
    const delivered = hours.delivered_seconds + excluded;
    tiles.push({
      key: "board-hours-counted",
      label: "Counted for board standing",
      // `durationText(0)` is "0m", which reads as a rounding artefact rather than as the
      // statement it is. A seller whose whole record is one client counts NOTHING, and that is
      // the cap's strongest claim — it should not arrive looking like a stray unit.
      value: hours.counted_seconds > 0 ? durationText(hours.counted_seconds) : "none",
      // Says what happened, what did not, and what to do — in that order, because the first
      // reading of a smaller number is that something was taken away. Nothing was: the time was
      // delivered, the money was paid and kept, and only the weight the board puts on a record
      // concentrated in one client has changed.
      note:
        `of ${durationText(delivered)} delivered. ` +
        // Named FIRST and separately, because the two withholdings are two different statements.
        // The cap says a record is concentrated in one client, which is not misconduct; this says
        // a sale was bought from the seller's own account, which is. Merging them would tell an
        // honest seller with one big client the harsher story and a self-dealer the gentler one.
        // FR-041 withholds FOUR credit types for one act, and hours and money are two of them. One
        // sentence covers both rather than a tile each: two tiles would read as two accusations,
        // and this file's own rule three hundred lines up is that the wallet's money is
        // deliberately not restated here — a second derivation of somebody's money is how a
        // dashboard starts contradicting itself.
        //
        // 🛑 But the money term is NOT nested inside the hours term, which is where it began and
        // where it was unreachable in the case it exists for. Either can fire alone.
        (excluded > 0 || earnedExcluded > 0
          ? (excluded > 0 ? `${durationText(excluded)} of that` : "") +
            (excluded > 0 && earnedExcluded > 0 ? ", and " : "") +
            (earnedExcluded > 0 ? `${moneyMinor(earnedExcluded, "USD")} of your earnings` : "") +
            `${excluded > 0 && earnedExcluded > 0 ? "," : ""} was bought from an account this ` +
            `market records as your own, which earns no board credit. ` +
            // Said only when the hours were untouched, because that is the reading a seller will
            // otherwise reach for: they check the hours figure, find it whole, and conclude the
            // money figure is a mistake. It is not — the two count different sales, which is why
            // one can be withheld without the other.
            (excluded > 0
              ? ""
              : `Your delivered time is untouched: board hours and board earnings are counted ` +
                `over different sales, so one can be withheld while the other is not. `)
          : "") +
        // And the cap's clause only where the cap ran. After an exclusion it has nothing to
        // withhold, and its sentence would be arithmetic about a rule that did not fire.
        (hours.capped
          ? `One buyer may be at most half of a seller's counted hours, so ` +
            `${durationText(hours.withheld_seconds)} is not counted here. `
          : "") +
        // 🔑 "Your MONEY and your fees", not "your earnings". Reassuring with
        // the very word the board column uses would be a dodge once money, not only hours, is
        // withheld. What is unchanged is the money: the wallet shows
        // every cent, and that figure is the one that is real. What changed is the weight.
        `Your money and your fees are unchanged: your wallet shows every cent, and that is the ` +
        `figure that is real. What changed is how much weight the board puts on the record; ` +
        `selling to more buyers is what moves it. Definition ${hours.definition}` +
        (earnedExcluded > 0 ? ` · ${hours.earned_definition}` : "") +
        `.`,
    });
  }

  const purchases = overview.purchases.filter(paidFor);
  const bought = purchases.reduce((total, slot) => total + slotSeconds(slot), 0);
  if (bought > 0) {
    tiles.push({
      key: "time-bought",
      label: "Time bought",
      value: durationText(bought),
      note: `across ${count(purchases.length, "purchase")}`,
    });
  }

  const claims = overview.claims ?? [];
  if (claims.length > 0) {
    // `Math.min` over ranks, not `claims[0]`: the wire's order is the board's, not a ranking of
    // YOUR boards, so the best standing is only the first row by accident.
    const best = Math.min(...claims.map((position) => position.rank));
    tiles.push({
      key: "boards-today",
      label: "Boards today",
      value: claims.length.toLocaleString("en-US"),
      note: `best standing #${best}`,
    });
  }

  const spend = claims.map((position) => ({
    minor: position.mine_minor,
    currency: position.currency,
  }));
  if (spend.some((row) => row.minor > 0)) {
    tiles.push({
      key: "rank-spend-today",
      label: "Paid for rank today",
      value: totalByCurrency(spend),
      // Named as spending, not as a balance: this money is gone, and today's boards are what it
      // bought. Tomorrow's board starts from zero (D48), which is the fact this note carries.
      note: "spent on today's boards; boards reset at midnight UTC",
    });
  }

  const links = overview.profile?.links ?? [];
  const clicks = links.reduce((total, link) => total + link.clicks, 0);
  const recentClicks = links.reduce((total, link) => total + link.clicks_7d, 0);
  if (clicks > 0) {
    tiles.push({
      key: "link-clicks",
      label: "Link clicks",
      value: clicks.toLocaleString("en-US"),
      // All time is the tile; the last seven days is the note, because a seller reading a total
      // wants to know whether it is still moving. Counted clicks, not requests — the API dedupes a
      // visitor's repeats — which is what makes the number worth putting on a tile at all.
      note: `through ${siteHost()}/out, all time · ${recentClicks.toLocaleString("en-US")} in the last 7 days`,
    });
  }

  return tiles;
}

/**
 * Sales and purchases merged into one list, newest slot first, capped.
 *
 * One list rather than two because the question this answers is "what has been happening", and a
 * person who both sells and buys lives on one timeline. The keys are side-prefixed so the two
 * halves cannot collide on a slot id.
 */
export function recentActivity(
  overview: Overview,
  limit = ACTIVITY_ROWS,
  // `now` decides which side of the refusal window a finished slot is on, so the activity list
  // says the same thing about a booking as the panel it links to. A parameter for the reason every
  // clock in this folder is one: the interesting instants are the boundaries.
  now: Date = new Date(),
): ActivityRow[] {
  // The sort key rides beside the row rather than inside it: `sortAt` is an epoch millisecond,
  // which is arithmetic, and the row is what renders. Keeping them apart means nothing has to
  // remember to strip it before the markup sees it.
  const rows: { readonly at: number; readonly row: ActivityRow }[] = [];
  for (const slot of overview.sales ?? []) {
    // D86: the counterparty on a SALE is whatever the seller is entitled to know, which before
    // settlement is nothing at all. The buyer's handle appears once the exchange has happened
    // and they have one; otherwise `counterpartyName` renders the role. It is never the account
    // id — that field is not on the wire, and this line does not read it.
    const buyer = slot.buyer_contact?.handle ?? "";
    rows.push({
      at: startedAt(slot),
      row: activityRow("sold", slot, buyer, viewHref("sales"), now),
    });
  }
  for (const slot of overview.purchases) {
    rows.push({
      at: startedAt(slot),
      row: activityRow("bought", slot, slot.seller, viewHref("purchases"), now),
    });
  }
  // Ordered by slot start, descending (rule 3). The key breaks ties so two renders of one payload
  // read the same way — several slots can share a start when a seller sells parallel blocks, and
  // `Array.prototype.sort`'s stability would then be taking the order from the sequence the two
  // loops above happen to be written in.
  rows.sort((left, right) => {
    const byStart = right.at - left.at;
    if (byStart !== 0) return byStart;
    return left.row.key < right.row.key ? -1 : 1;
  });
  return rows.slice(0, limit).map((entry) => entry.row);
}

/** The slot's start as an epoch millisecond; an unparseable one sorts last rather than as `NaN`. */
function startedAt(slot: SlotSummary): number {
  const at = Date.parse(slot.start_at);
  return Number.isNaN(at) ? Number.NEGATIVE_INFINITY : at;
}

function activityRow(
  side: "sold" | "bought",
  slot: SlotSummary,
  counterparty: string,
  href: string,
  now: Date,
): ActivityRow {
  // Which side is reading changes what the same slot MEANS — "Waiting on you" is the buyer's
  // sentence and "With the buyer" is the seller's — so the row asks for its own side's label
  // rather than one neutral word that would be wrong for one of them.
  const reader: Side = side === "bought" ? "buyer" : "seller";
  return {
    key: `${side}-${slot.id}`,
    side,
    counterparty,
    duration: durationText(slotSeconds(slot)),
    when: slotRange({ start: slot.start_at, end: slot.end_at }),
    amount: moneyMinor(slot.amount_minor, slot.currency),
    // The state as this account reads it — the same function the panel this row links to renders
    // from, so the summary and the panel cannot describe one booking two ways.
    state: slotState(slot, reader, now).label,
    href,
  };
}

/** The overview's opening sentence when there are no figures yet, and which case produced it. */
export type SetupIntro = {
  /** Stable key — the `data-` attribute and what a test asserts on. */
  readonly key: "new" | "bidding" | "listed";
  readonly text: string;
};

/**
 * What to SAY above the setup list — because "nothing has happened on this account yet" is not
 * always true when there are no figures to show.
 *
 * `statTiles` emits a tile only for a figure that happened, and the route treats an empty result
 * as the empty state. That is right, but it made the panel underneath tell two lies:
 *
 *  1. **A buyer with a live bid** has no sales, no purchases, no claims and no link clicks — no
 *     tiles — so they were shown a SELLER's onboarding checklist under the sentence "nothing has
 *     happened on this account yet". Their money is in a standing bid. Something has very much
 *     happened, and the panel that says otherwise is the first thing they read after signing in.
 *  2. **A seller who finished setting up** but has not sold reads the same sentence over a list of
 *     ticks. The list is done; what they are waiting for is a buyer, which is a different thing to
 *     be told and points at a different next step.
 *
 * The checklist itself is unchanged in either case — it is still the thing that turns an account
 * into a market — and this only decides the sentence that introduces it.
 */
export function setupIntro(overview: Overview): SetupIntro {
  if (overview.bids.length > 0) {
    return {
      key: "bidding",
      text:
        "You have bids in play. Nothing has been bought or sold on this account yet, so there is " +
        "no summary to show. Your bids are live, and Bids says where each one stands and " +
        "what has happened to its money.",
    };
  }
  if (overview.account.handle && overview.listing !== null) {
    return {
      key: "listed",
      text:
        "You are listed and selling, and nothing has been bought from you yet, so there is " +
        "nothing to summarise. What is left is the part that brings buyers to the page.",
    };
  }
  return {
    key: "new",
    text: "Nothing has happened on this account yet, so there is nothing to summarise. Here is what turns it into a market.",
  };
}

/**
 * Setting up, in the order it is actually done, with the boxes the SERVER can see ticked.
 *
 * Doc 06 lists "share your page" as the last step. It is not a step here, and that is deliberate:
 * nothing in the payload can ever observe a share, so it would be a box that can never be ticked —
 * which is not a checklist item, it is a chore the page cannot mark done. The route says it as the
 * sentence it is, after the list.
 */
export function onboardingSteps(overview: Overview): ChecklistStep[] {
  const profile = overview.profile;
  const named = Boolean(profile?.display_name?.trim() || profile?.bio?.trim());
  // The handle gates the whole seller half of the page, so before it exists the four steps below
  // it have no control to link to. `selling` is that gate, applied once rather than repeated.
  const selling = Boolean(overview.account.handle);
  const when = (ready: boolean, href: string) => (ready ? href : null);
  return [
    {
      key: "handle",
      text: `Claim your handle: one name, one page, one market at ${siteHost()}/@<handle>.`,
      done: selling,
      // The claim form is the panel that DISAPPEARS once the handle exists, so its link is
      // exactly as conditional as the others — inverted.
      href: when(!selling, viewHref("claim")),
      cta: "Claim",
    },
    {
      key: "listing",
      text: "Create your listing: the block you sell and the floor you sell it at.",
      done: overview.listing !== null,
      href: when(selling, viewHref("sell")),
      cta: "Create",
    },
    {
      key: "profile",
      text: "Write your card: your name and what a buyer gets from your time.",
      done: named,
      href: when(selling, viewHref("profile")),
      cta: "Write",
    },
    {
      key: "links",
      text: `Add a link: where else you are, click-counted through ${siteHost()}/out.`,
      done: (profile?.links.length ?? 0) > 0,
      href: when(selling, viewHref("profile")),
      cta: "Add",
    },
    {
      key: "rank",
      // D34 — rank is paid, and every board says so. The citation is not IN this sentence,
      // where it would render to a seller as "(D34)": a ruling id, on a checklist,
      // that means nothing to a seller. The ruling belongs in this comment; the reason
      // belongs in the sentence.
      text: "Claim rank on a board: paid rank is how buyers find you.",
      done: (overview.claims ?? []).length > 0,
      href: when(selling, viewHref("tags")),
      // "Claim rank", never a bare "Claim": on its own it reads like a refund.
      cta: "Claim rank",
    },
  ];
}

/** The URL that selects a view. One place, so a link and the resolver cannot disagree. */
export function viewHref(view: DashView): string {
  return `?view=${view}`;
}

/**
 * Which view the URL asks for — the requested one when it is a real view, the overview otherwise.
 *
 * Pure URL in, view out: no overview payload, because the answer must be the same on the server
 * (which renders it) and in the sidebar (which marks it current), and the sidebar has no payload.
 * Whether the account can USE the view is a separate question, asked by `viewNeedsHandle` at the
 * render site — conflating the two here is what would turn a stale `?view=sell` bookmark into a
 * silent bounce instead of an explanation.
 *
 * `tagPrefill` is the second seam, and the easiest one to break. FOUR doors hand this page a tag
 * to claim — the home board's claim widget, the `/tag/<tag>` CTA, `/claim`, and `/sell`
 * (`?claim_tag=`), plus `/sell/tags`' "Start a new tag" (`?tag=`) — and the form that consumes all
 * of them lives in the boards panel. With one panel on screen at a time those links have to
 * SELECT it, or each of them opens a dashboard that looks like it dropped the tag on the floor.
 * Pass whichever of the two parameters is present.
 *
 * An explicit `?view=` still wins, so `?view=sell&claim_tag=x` means what it says.
 */
export function resolveView(
  requested?: string | string[],
  tagPrefill?: string | string[],
): DashView {
  // A repeated parameter (`?view=sell&view=tags`) arrives as an array, which is not a view — the
  // same discipline `prefilledTag` applies to `?tag=`. Anything that is not one string falls to
  // the overview rather than being coerced into a guess about which of the two was meant.
  const asked = typeof requested === "string" ? requested : undefined;
  const known = DASH_VIEWS.find((view) => view === asked);
  if (known) return known;
  if (!asked && typeof tagPrefill === "string" && tagPrefill.trim()) return "tags";
  return "overview";
}

/**
 * The pause control's state: what the button says, what it posts, and what — if anything — the
 * seller must be told about WHEN it takes effect (D43, review A7).
 *
 * ## Why this is a function rather than three ternaries in the panel
 *
 * The panel keyed all three off `listing.mode === "paused"`, and mid-round that is the wrong
 * question. D43 rule 1 forbids a pause from cancelling a live auction with standing bids, so a
 * seller who presses Pause during a round gets `mode: "auction"` back — correctly — and the panel
 * therefore went on saying "Pause selling" over a hidden field posting `paused=true` again. The
 * button was a no-op that looked like a button that had never been pressed.
 *
 * The honest question is the seller's INTENTION (`listing.paused`), and the mode only decides
 * whether it has landed yet. Both live in this one function so the label, the payload and the
 * notice cannot disagree with each other — which is exactly how they disagreed before.
 */
export type PauseControl = {
  /** True when the seller has asked to stop selling, landed or not. */
  readonly paused: boolean;
  /** The button's text. */
  readonly label: string;
  /** What the form posts — always the OPPOSITE of the current intention. */
  readonly posts: "true" | "false";
  /**
   * The sentence to show, or `null` when there is nothing to explain.
   *
   * Non-null only in the one state where the button's effect is not immediate: paused while a
   * round is open. Saying it in the other states would be noise, and noise is how a real notice
   * gets ignored.
   */
  readonly pending: string | null;
};

/** The listing fields this reads — a `Pick`, so a fixture cannot need the whole market payload. */
type PauseInput = Pick<ListingView, "mode"> & { readonly paused?: boolean };

export function pauseControl(listing: PauseInput): PauseControl {
  // `mode === "paused"` is kept in the predicate deliberately: it is the idle branch's way of
  // saying the same thing, and an older payload without the flag must still drive the button.
  const paused = listing.paused === true || listing.mode === "paused";
  return {
    paused,
    label: paused ? "Resume selling" : "Pause selling",
    posts: paused ? "false" : "true",
    pending:
      paused && listing.mode === "auction"
        ? "Pausing takes effect when the current auction closes. The open round runs to its end " +
          "and the winning bid stands. No new slot opens after it."
        : null,
  };
}

/**
 * The `?view=` a URL asked for when it is not a view this dashboard has — `null` otherwise.
 *
 * ## Why this is a second function beside `resolveView`
 *
 * `resolveView` answers "which panel do I render", and its fallback to the overview is right: a
 * dashboard must never render an empty canvas. But it is a LOSSY answer, and the loss is
 * user-visible. `?view=nosuchview` and `?view=claim` on an account that already holds a handle
 * both resolve to `#dash-overview` — a page that, alone, neither shows what was asked for nor says
 * it has not. `pages-and-ia.md` §IA principles 2 rules that *every meaningful state has a URL*; a URL
 * that silently resolves to a different state is the same lie a fragment with no target tells,
 * and a bookmark or a typo is exactly how a reader meets it.
 *
 * So the requested view survives the resolution, and the route renders the reason beside the
 * fallback panel. Pure URL in, string out, for the same reason `resolveView` is: the server picks
 * the panel before the first byte and the sidebar marks the same item current from the same query.
 *
 * A repeated parameter (`?view=a&view=b`) arrives as an array and is not a name — the same
 * discipline `resolveView` applies. An empty or whitespace-only `?view=` is a parameter with no
 * name in it and is treated as absent, because "you asked for nothing" is not a view that is
 * missing.
 */
export function unknownView(requested?: string | string[]): string | null {
  if (typeof requested !== "string") return null;
  const asked = requested.trim();
  if (!asked) return null;
  return DASH_VIEWS.some((view) => view === asked) ? null : asked;
}

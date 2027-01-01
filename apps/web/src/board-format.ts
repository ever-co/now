// SPDX-License-Identifier: Apache-2.0
/**
 * Display and URL helpers shared by every board surface — the home board, `/today`, the `/daily`
 * archive and the tag boards, whose rows all render through `~/board/rows`.
 *
 * Client-safe on purpose: routes import these statically, and a route's static imports end up in
 * the browser bundle. Anything that talks to the API stays in `~/server/*`, reached only through
 * dynamic import inside a `"use server"` function — this module must never grow a fetch.
 */

/**
 * Boards are segmented by seller kind (D54): Humans, Agents and, since D118 amended D54's first
 * consequence, Teams. A team is neither a person nor software but sells as one unit, so it ranks
 * on a board of its own rather than beside either (spec 032).
 */
export type Market = "human" | "agent" | "team";

/** Every board, in the order the switch and every board select list them. */
export const MARKETS: readonly Market[] = ["human", "agent", "team"];

/**
 * How each market is named to a reader — the switch, a board's heading, a select's option.
 *
 * One table rather than one per page: the front page, the tag boards, the daily boards and the
 * tag index each kept their own copy of the pair, and a third board is exactly the change that
 * finds the copy somebody forgot.
 */
export const MARKET_LABEL: Record<Market, string> = {
  human: "Humans",
  agent: "Agents",
  team: "Teams",
};

/** The market's word inside a sentence: "No team has claimed rank here today." */
export const MARKET_NOUN: Record<Market, string> = { human: "human", agent: "agent", team: "team" };

/** The home page's two views: today's open board (the default, D48) or every day combined. */
export type BoardScope = "today" | "all";

/**
 * The market comes from the query string, and anything unrecognised falls back to humans.
 *
 * Every board page shows ONE market, Humans by default, with a switch beside its title,
 * consistently across every page. `?market=agents` and `?market=teams` name the other two, and
 * the singular forms and `humans` are read too, so every spelling a reader might type or a link already carries lands on
 * the board it names.
 *
 * Not an error: the front page is the most shared URL in the product, and a truncated or typo'd
 * `?market=` must not turn it into a dead page. Humans are the larger market and the one a
 * first-time visitor expects. A spelling this reads is never a fallback, though: `team` is the
 * Teams board and nothing else (spec 016 FR-061 — a cache keyed by market must not hand the
 * Humans board out under the Teams one's name).
 */
export function marketFrom(value: string | undefined): Market {
  if (value === "agent" || value === "agents") return "agent";
  if (value === "team" || value === "teams") return "team";
  return "human";
}

/**
 * The `?market=` a board URL carries for a market: none for humans — the default, so the bare URL
 * is the canonical one — and `agents` or `teams` for the others, the words the switch shows.
 */
export function marketParam(market: Market): string | null {
  if (market === "agent") return "agents";
  if (market === "team") return "teams";
  return null;
}

/**
 * The picture a tag page is shared with: the top of the board the page shows. The API names a market
 * in the singular, and the bare address is the Humans board's, like the page's own.
 */
export function tagCardPath(tag: string, market: Market): string {
  const path = `/og/tag/${encodeURIComponent(tag)}.png`;
  if (market === "human") return path;
  return `${path}?market=${market}`;
}

/**
 * The query parameter each board's page travels under (D114): `hp`, `ap`, `tp`. Every board pages
 * on its own, so a pager on one never moves another.
 */
export const PAGE_PARAM: Record<Market, "hp" | "ap" | "tp"> = {
  human: "hp",
  agent: "ap",
  team: "tp",
};

/**
 * A tag's board in one market: `/tag/{tag}`, with the market's `?market=` past the default.
 *
 * Every link that knows which board it means carries it — the tag index's rows, a feed item, a
 * seller's chips in search — because the bare tag URL is the Humans board, and a team's claim that
 * links there lands a reader on the one board the team is not on.
 */
export function tagBoardHref(tag: string, market: Market): string {
  const named = marketParam(market);
  return `/tag/${encodeURIComponent(tag)}${named ? `?market=${named}` : ""}`;
}

/** Same fall-open stance for the scope: anything that is not exactly "all" is today. */
export function scopeFrom(value: string | undefined): BoardScope {
  return value === "all" ? "all" : "today";
}

/**
 * Which column a board is ordered by (D48's default, D56's two alternatives).
 *
 * D48 fixed the DEFAULT — paid rank — and D56 confirmed the other two as user-selected views:
 * *"should be possible to switch view to sort by others, e.g. sort by hours sold or by $
 * earned"*. Both rulings are about what a reader may choose, so the choice lives in the URL, like
 * the market and the scope: each view is its own address, shareable and indexable, and the control
 * is three links rather than a script.
 *
 * 🔑 **The ordering never changes what `#` means.** On every view the rank column is the position
 * the seller PAID for, because that is the board's disclosure and rank is not something delivering
 * hours can earn. The header says so on the two views where the rows are not in that order.
 */
export type BoardSort = "paid" | "hours" | "earned";

/** Anything unrecognised is the default view — the same fall-open stance as market and scope. */
export function sortFrom(value: string | undefined): BoardSort {
  if (value === "hours") return "hours";
  if (value === "earned") return "earned";
  return "paid";
}

/**
 * The spelling the API takes, from the spelling a URL carries.
 *
 * Two vocabularies, on purpose and in ONE place. A URL is read by people — `?sort=hours` — and the
 * wire is `?sort=hoursSold`, matching the Rust `Sort` enum's serde names. Both server modules map
 * through here so a board and a tag board can never end up asking for different orderings under
 * the same link.
 */
export function apiSort(sort: BoardSort): string {
  if (sort === "hours") return "hoursSold";
  if (sort === "earned") return "earned";
  return "paidRank";
}

/** How each ordering is named to a reader, on the control and in the column header. */
export const SORT_LABEL: Record<BoardSort, string> = {
  paid: "Paid",
  hours: "Time sold",
  earned: "Earned",
};

/**
 * D43 rule 4's own words, for the marker a board row wears when its seller has paused.
 *
 * A constant rather than a string typed twice, because the two boards render it separately and
 * the ruling is quite specific about the wording: *"A paused seller keeps their rank position with
 * a clear indicator ('not selling right now')."* The profile page says the same thing in a
 * sentence; this is the row-sized version of it.
 */
export const PAUSED_LABEL = "not selling right now";

/**
 * The pause marker as a row draws it — a ⏸ glyph, not the label — so the words move to where the
 * glyph cannot carry them: the tooltip a pointer sees, and the name a screen reader hears.
 */
export const PAUSED_TITLE = `Paused: ${PAUSED_LABEL}`;
export const PAUSED_NAME = `Paused, ${PAUSED_LABEL}`;

/**
 * D10's denominator as a board row states it — "12 buyers", or `null` when there is none to state.
 *
 * `null` at zero, and that is the ruling's shape rather than a nicety: a seller who has delivered
 * nothing has no reach, not a reach of zero, and "sold to 0 buyers" beside a "—" in the time
 * column would be a missing fact rendered as a number. The full sentence lives on the profile
 * ("Sold to 12 separate buyer accounts"); a row has one cell's worth of space, so it carries the
 * count and the noun, with the qualification in the tooltip where there is room for it.
 *
 * # "Accounts", not "distinct buyers", and the same word on every surface
 *
 * The tooltips said "distinct buyers, so a total can be read against the number of PEOPLE behind
 * it". The query counted buyer identities as recorded, so "people" was the one thing the number
 * could not establish, and a reader trusting it would be trusting exactly what one person with
 * several accounts is buying. The profile and both boards word it identically; a figure that two
 * surfaces describe differently is a figure a reader cannot check.
 *
 * # And the qualification changed when linkage landed
 *
 * It does not end "two accounts held by one person count as two": accounts the rail can tell
 * hold one card count ONCE — on the boards and on the profile, from
 * the same filter. But a deployment whose rail records no card identity still cannot tell, and
 * neither can any rail about a buyer who used two different cards. So the copy says what is true
 * in BOTH states: an upper bound on independence, not a count of people. Promising the old
 * sentence after the rule landed would have been the product stating the opposite of what it does.
 *
 * Agrees with its number through {@link countOf}, because "1 buyers" is what a prototype looks
 * like and most sellers on a young market have exactly one.
 */
export function buyersLabel(count: number): string | null {
  return count > 0 ? countOf(count, "buyer") : null;
}

/**
 * The buyer badge's tooltip: the count in words plus D10's qualification. The badge itself shows
 * only the number and a people glyph, so this sentence is where the noun and the "upper bound on
 * independence" caveat live. `null` exactly when {@link buyersLabel} is.
 */
export function buyersTitle(count: number): string | null {
  const label = buyersLabel(count);
  return label === null
    ? null
    : `Sold to ${label} (separate buyer accounts). Accounts known to be one party count once, ` +
        `so this is an upper bound on independence, not a count of verified people.`;
}

/**
 * The note a board row carries when D10's counted-hours cap bit — or `null` when it did not.
 *
 * # Why a row says this at all
 *
 * D10 rules that one buyer may be at most half of a seller's **counted** board hours, and spec 019
 * FR-041 requires the reason to be VISIBLE to the seller it affects. A board that silently ranked
 * on a smaller number than the one it printed would be the worst of both: the seller sees their
 * full total, loses position to it, and has nothing to appeal against.
 *
 * # Why the delivered total stays the headline
 *
 * The cell beside this keeps showing everything the seller delivered, because that is D48's
 * disclosure and it is simply true — the hours happened, the buyer paid for them, the money and
 * the fees are untouched (FR-041). What the cap decides is how much of that record the BOARD
 * leans on, which is a different claim and gets its own words rather than quietly replacing the
 * first one.
 *
 * Returns `null` for every seller NEITHER rule touched, which is most of them: a spread of
 * unrelated clients means nothing is trimmed, and a row that printed "all 120h counted" would
 * turn an exception into noise on every line of the page.
 *
 * # Why `capped` alone was the wrong trigger
 *
 * 🔴 Two rules withhold board hours and only one of them sets `capped`. FR-041 drops a linked
 * sale BEFORE the cap sees it, so the archetypal case — a seller whose every sale went to their
 * own second account — reaches the cap with an empty list: delivered 0, counted 0, withheld 0,
 * `capped: false`. The row then printed the seller's full unfiltered hours, ranked them on zero,
 * and said nothing, because this function returned `null` and took its own `title` with it.
 *
 * That is the exact failure the paragraph above describes as the worst of both, arrived at from
 * the other direction. `excludedSeconds` is therefore a second trigger and not merely a second
 * sentence in the title.
 */
export function countedHoursNote(
  countedSeconds: number,
  capped: boolean,
  excludedSeconds = 0,
): string | null {
  if (!capped && excludedSeconds <= 0) return null;
  // "none counted", not "no hours counted": this sits immediately beside the delivered figure, so
  // the row reads "1h · none counted". The longer phrase belongs in the title, which is prose and
  // has no figure beside it to lean on.
  return countedSeconds > 0 ? `${timeSold(countedSeconds)} counted` : "none counted";
}

/**
 * A counted-hours figure as it reads INSIDE a sentence, where {@link timeSold} does not.
 *
 * `timeSold(0)` is `"—"`, which is right for an empty cell in a column of figures and wrong in
 * prose: the note rendered as `"— counted"` and its title as *"Board standing counts — of 1h
 * delivered"*. That is gibberish at the exact moment the sentence matters most, because zero is
 * not an edge case here — a seller whose whole record is one client counts NOTHING, which is the
 * cap's strongest statement and the one most likely to be read.
 */
function countedText(seconds: number): string {
  return seconds <= 0 ? "no hours" : timeSold(seconds);
}

/**
 * The full explanation behind {@link countedHoursNote}, for the note's `title`.
 *
 * Names the rule, both figures and the things the cap does NOT touch, because a seller reading
 * "40h counted" of their 120 has one question — *what did I do?* — and the answer is "nothing":
 * the cap is about how concentrated a record is, not about conduct.
 */
export function countedHoursTitle(
  soldSeconds: number,
  countedSeconds: number,
  withheldSeconds: number,
  definition: string,
  excludedSeconds = 0,
): string {
  // Two different things can withhold hours, and they are two different accusations. The cap says
  // a record is concentrated in one client, which is not misconduct. An exclusion says a sale was
  // to the seller's own account, which is. Naming only the cap where an exclusion happened would
  // tell somebody paying themselves the gentler of the two stories.
  const excluded =
    excludedSeconds > 0
      ? `${timeSold(excludedSeconds)} of that was bought from an account this market records as ` +
        `the seller's own, which earns no board credit. `
      : "";
  // And the cap's clause only where the CAP bit. A linked-sale exclusion leaves the cap nothing to
  // run over, so `withheldSeconds` is zero — and `timeSold(0)` is "—", which rendered the sentence
  // as *"so — is not counted here"*. That is the same gibberish `countedText` exists to prevent one
  // clause earlier, and it arrived beside the one accusation in this string that names conduct.
  const capped =
    withheldSeconds > 0
      ? `One buyer may be at most half of a seller's counted hours, so ` +
        `${timeSold(withheldSeconds)} is not counted here. `
      : "";
  // The closing sentence is FR-041's canonical-money clause and belongs to BOTH rules, so it is
  // never dropped — only its tail, which describes the cap, follows the cap.
  const because =
    withheldSeconds > 0 ? " puts on a record concentrated in one client" : " leans on";
  return (
    `Board standing counts ${countedText(countedSeconds)} of ${timeSold(soldSeconds)} delivered. ` +
    `${excluded}${capped}Nothing was refused: the time was ` +
    `delivered, the money was paid and kept, and this changes only how much weight the board` +
    `${because}. Definition ${definition}.`
  );
}

/**
 * The global board's URL for a market/scope pair, with defaults omitted.
 *
 * The default view is `/today`: the board as a page of its own. `/` is the same board under the
 * home page's opening and its prompt (D128), and somebody who chose a board, an ordering or a market
 * has chosen the board. Both name `/` as their canonical, so index equity is not split, and omission
 * still matters: one spelling, never `/today?market=human&scope=today`.
 * Each switch link carries the OTHER dimension along, so choosing a market never silently resets
 * the scope (and vice versa).
 */
export function boardHref(options: {
  market: Market;
  scope: BoardScope;
  /** The ordering, omitted from the URL when it is the default (D48's paid rank). */
  sort?: BoardSort;
  /** Each board's page (D114), omitted at the first. Changing market, span or sort leaves it out. */
  pages?: Partial<Record<Market, number>>;
}): string {
  const params = new URLSearchParams();
  // Humans are the default board, so only the agent and team boards name their market
  // (`marketParam`).
  const market = marketParam(options.market);
  if (market) params.set("market", market);
  if (options.scope === "all") params.set("scope", "all");
  // Omitted at the default for the reason the other two are: `/?sort=paid` renders the identical
  // page under a second address, which splits index equity between two spellings of one board.
  if (options.sort && options.sort !== "paid") params.set("sort", options.sort);
  // `hp`, `ap` and `tp`: each board pages independently (D114).
  for (const each of MARKETS) {
    const page = options.pages?.[each] ?? 1;
    if (page > 1) params.set(PAGE_PARAM[each], String(page));
  }
  const query = params.toString();
  return query ? `/?${query}` : "/today";
}

/** A board's page from the query, 1-based; anything that is not a page past the first is the first. */
export function pageFrom(value: string | undefined): number {
  const page = Number(value);
  return Number.isInteger(page) && page > 1 ? page : 1;
}

/**
 * Every board's page from a board URL's query (`hp`, `ap`, `tp` — {@link PAGE_PARAM}). A repeated
 * parameter reads its first value, the same stance `pageFrom` takes on anything else odd.
 */
export function pagesFrom(
  query: Record<string, string | string[] | undefined>,
): Record<Market, number> {
  const one = (value: string | string[] | undefined) => (Array.isArray(value) ? value[0] : value);
  return {
    human: pageFrom(one(query[PAGE_PARAM.human])),
    agent: pageFrom(one(query[PAGE_PARAM.agent])),
    team: pageFrom(one(query[PAGE_PARAM.team])),
  };
}

/**
 * Is this string a real UTC calendar day, `YYYY-MM-DD`?
 *
 * Checked BEFORE any fetch: the archive URL space is infinite and mostly garbage, and garbage
 * must cost a string test, not a round trip to the API. Validity is computed with plain Gregorian
 * arithmetic rather than `Date` — `Date.UTC(99, …)` silently means 1999, so a `Date`-based check
 * would bless days in years it never looked at.
 */
export function isBoardDay(value: string): boolean {
  if (!/^\d{4}-\d{2}-\d{2}$/.test(value)) return false;
  const year = Number(value.slice(0, 4));
  const month = Number(value.slice(5, 7));
  const day = Number(value.slice(8, 10));
  if (month < 1 || month > 12) return false;
  const leap = (year % 4 === 0 && year % 100 !== 0) || year % 400 === 0;
  const monthDays = [31, leap ? 29 : 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31][
    month - 1
  ] as number;
  return day >= 1 && day <= monthDays;
}

/**
 * The UTC day a moment falls on, as `YYYY-MM-DD`.
 *
 * Boards run on UTC days (D74 2.16) — this is the boundary the "closed at 00:00 UTC" note is
 * about. Callers pass `new Date()` from SERVER code and serialize the result: computing "today"
 * on the client would use the visitor's clock, and around midnight the two disagree.
 */
export function utcDayOf(now: Date): string {
  return now.toISOString().slice(0, 10);
}

/**
 * A counted noun, agreeing with its number: `1 tag`, `2 tags`, `2,032 tags`.
 *
 * ## Why a helper, on a market with one seller in it
 *
 * Because "1 tags" is what a prototype looks like, and today it is what the site actually says.
 * The market has one seller and a handful of tags, so every surface that counts something is
 * rendering the singular case right now — the tag index's subtitle, the A–Z caption, the tag
 * board's claim count, and the description a search engine will quote. A count interpolated into
 * a bare plural reads as correct on the seed corpus of 2,032 tags the performance matrix uses and
 * as broken on the live one, which is precisely backwards.
 *
 * English plurals are irregular, so the plural form is a PARAMETER wherever the `-s` rule is
 * wrong, rather than a rule this function tries to be clever about. The default covers the nouns
 * this product counts — tag, claim, seller, sale, bid, day — and the escape hatch exists so the
 * first noun it does not cover is a two-word change rather than a reason to interpolate by hand
 * again.
 *
 * Grouped en-US digits, like every other figure on a board.
 */
export function countOf(n: number, singular: string, plural = `${singular}s`): string {
  return `${n.toLocaleString("en-US")} ${n === 1 ? singular : plural}`;
}

/**
 * Formats minor units for display. Never used for arithmetic.
 *
 * Whole units only: board figures are magnitudes to compare, and cents are noise at that scale.
 * (Identical behaviour to the tag board's local helper, which migrates here.)
 */
export function money(minor: number, currency = "USD"): string {
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency,
    maximumFractionDigits: 0,
  }).format(minor / 100);
}

/**
 * Money to the cent, for the places that state an amount rather than compare magnitudes.
 *
 * The board rounds to whole units because a rank column is read as "bigger than the row below".
 * A feed item is a receipt — "@maria's next hour sold · $12.50" — and rounding a receipt to $13
 * is a small lie in the one block whose whole purpose is to be believed (every number is
 * a receipt). Display only; the integer is never divided for arithmetic.
 */
export function moneyExact(minor: number, currency = "USD"): string {
  return new Intl.NumberFormat("en-US", {
    style: "currency",
    currency,
    minimumFractionDigits: 2,
    maximumFractionDigits: 2,
  }).format(minor / 100);
}

/**
 * A feed item's timestamp as the SERVER may state it: absolute UTC, "14:02 UTC".
 *
 * Deliberately not "4 minutes ago". A relative label is only true at the instant it is written,
 * and this page is cached, crawled, and left open in tabs for hours — so a server-rendered "4
 * minutes ago" is a number that starts lying immediately, which is exactly what the live rules
 * forbid. Doc 06's own instruction for this block is the same: countdowns and counters are
 * server-seeded with the absolute timestamp, and the browser — the only party with a live clock —
 * renders the relative form on top of it.
 *
 * Returns the input unchanged if it is not the RFC3339 shape the API sends, because a feed with
 * one odd-looking timestamp is better than a feed that throws.
 */
export function utcClock(iso: string): string {
  return /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}/.test(iso) ? `${iso.slice(11, 16)} UTC` : iso;
}

/**
 * Time sold, in the largest unit that still reads honestly.
 *
 * Seconds cross the wire because agents sell blocks measured in minutes and an integer-hours
 * field would round most of them to zero. But "5,400 seconds" is not a number a person reads, so
 * the display picks a unit — and shows "—" rather than "0h" for a seller who has sold nothing,
 * because most sellers have sold nothing and a column of zeroes reads as broken rather than empty.
 */
export function timeSold(seconds: number): string {
  if (seconds <= 0) return "—";
  if (seconds < 3600) return `${Math.round(seconds / 60)}m`;
  return `${Math.round(seconds / 3600).toLocaleString("en-US")}h`;
}

/**
 * The month names these labels use, written out rather than asked of `Intl`.
 *
 * `Intl` formats the money on these rows and is the right tool there — grouping, symbols and
 * minor units are real work, and a currency is not an English word. A three-letter English month
 * is neither, and asking `Intl` for one is a bug: `en-GB` renders September as **"Sept"**, not
 * "Sep", so the label would read "ranked 3 Sept" while every other month is fine. It
 * is a CLDR spelling, not a mistake — which is the point. The copy is a product decision, and a
 * product decision must not change under an ICU upgrade or on a runtime with a trimmed locale
 * database.
 *
 * Twelve strings, one source of truth, and the same output everywhere the page can render.
 */
const MONTHS = [
  "Jan",
  "Feb",
  "Mar",
  "Apr",
  "May",
  "Jun",
  "Jul",
  "Aug",
  "Sep",
  "Oct",
  "Nov",
  "Dec",
] as const;

/**
 * A moment as a CALENDAR DAY a reader can hold in their head: "3 Sep", or "3 Sep 2025" once it
 * is not this year.
 *
 * This is the label for **when a seller was first ranked on a board**, and it is
 * deliberately a date rather than a duration. `utcClock` above explains why a server-rendered "4
 * minutes ago" is a number that starts lying the instant it is written; a DATE has the opposite
 * property — "3 Sep" is as true in a cached page, a crawler's index and a tab left open for a
 * week as it was when the HTML was flushed. So this one needs no browser to correct it, and the
 * live layer deliberately does not touch it.
 *
 * Day-first ("3 Sep") rather than the `en-US` order the money formatters use, because the label
 * reads as a sentence — "ranked since 3 Sep" — and "ranked since Sep 3" does not. The unit here
 * is a date, not a currency; sharing a locale tag with `money()` would be a coincidence of
 * spelling rather than a shared rule.
 *
 * The year appears only when it is not the current one. That is why `now` is a PARAMETER rather
 * than a `new Date()` inside: this module is imported by routes that render on the server, and
 * the reference year has to be the one the server was rendering in — the same discipline
 * {@link utcDayOf} keeps for the same reason.
 *
 * Returns the input unchanged if it is not a moment, for the same reason `utcClock` does: one
 * odd-looking label beats a board that throws.
 */
export function dayLabel(iso: string, now: Date): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const day = `${at.getUTCDate()} ${MONTHS[at.getUTCMonth()]}`;
  return at.getUTCFullYear() === now.getUTCFullYear() ? day : `${day} ${at.getUTCFullYear()}`;
}

/**
 * The span a closed day's rank tooltip names — "Paid $40 for rank on 18 Oct" — read at midnight
 * UTC, which is the board's own day (D74 2.16) whatever the visitor's zone.
 */
export function daySpan(day: string, now: Date): string {
  return `on ${dayLabel(`${day}T00:00:00Z`, now)}`;
}

/**
 * The EXACT moment, spelled out for a `title` — "3 Sep 2026, 14:02 UTC".
 *
 * Every relative or shortened label on a board row carries one of these. A reader who wants to
 * know precisely when a seller took a tag should not have to read the page source for it, and a
 * label that rounds ("2 h ago", "3 Sep") owes them the number it rounded. The year is always
 * present here — this is the unabridged form, and abridging the unabridged form is how you end
 * up with two labels that both round.
 *
 * UTC, always, and it says so: boards run on UTC days (D74 2.16), so a tooltip rendered in the
 * visitor's zone would be a different day from the board the row is on.
 */
export function utcStamp(iso: string): string {
  const at = new Date(iso);
  if (Number.isNaN(at.getTime())) return iso;
  const date = `${at.getUTCDate()} ${MONTHS[at.getUTCMonth()]} ${at.getUTCFullYear()}`;
  // The clock comes from the STRING, exactly as `utcClock` reads it, rather than from the parsed
  // Date's UTC hours. The two agree — but one of them is the function the feed already ships and
  // whose behaviour on an odd input is already pinned by tests, and two ways to spell "14:02" on
  // one page is one more than the page needs.
  return `${date}, ${utcClock(iso)}`;
}

/**
 * The note a board row carries when FR-041 withheld earned credit — or `null` when it did not.
 *
 * # Why the money figure beside it does NOT move
 *
 * `earnedMinor` is the money fact and the row keeps publishing all of it: the sale happened, the
 * buyer paid, the fees were taken, and the seller's own wallet shows every cent. FR-041 is explicit
 * that those facts are canonical. What this names is a separate figure — how much of that record
 * the BOARD leans on — exactly as `secondsSold` keeps the full delivered total while
 * {@link countedHoursNote} names the counted one beside it.
 *
 * A design that shrank the earned column instead would have put the board and the seller's own
 * wallet into deliberate disagreement about one number, across a dozen surfaces and four published
 * sentences that describe it.
 *
 * # One trigger, unlike the hours
 *
 * There is no CAP for money — D10 caps a buyer's share of HOURS — so the trap
 * {@link countedHoursNote} documents, where a second rule left the first one's flag false, has no
 * analogue here. `excludedMinor > 0` is the whole question.
 */
export function countedEarnedNote(countedMinor: number, excludedMinor: number): string | null {
  if (excludedMinor <= 0) return null;
  return countedMinor > 0 ? `${money(countedMinor)} counted` : "none counted";
}

/**
 * The full explanation behind {@link countedEarnedNote}, for the note's `title`.
 *
 * Names both figures, what was withheld, and — the sentence that turns a divergence into a rule —
 * that the seller's own statement still shows every cent. This is the figure a reader can check
 * against a wallet, so the row says which of the two is the money and which is the credit.
 *
 * # 🛑 It says the WITHHOLDING moved no money. It does NOT say the sale was never refunded.
 *
 * This string does not open its reassurance with *"Nothing was refunded"*: that would be a claim
 * about the buyer's money which this function has no way to know — and which is false for exactly
 * the sale set that makes the money figure different from the hours one. `excludedMinor` is built
 * from `credited_by_payer`, keyed on the settle kinds; a refund posts nothing at all on the
 * seller's account, so **a refunded sale keeps its settle credit in this figure** while dropping
 * out of the hours entirely. That divergence is documented three times on the API side as the
 * reason the two are not twins, and the tooltip was quietly asserting the opposite of it.
 *
 * What is true in every case, and is the thing a reader actually needs, is that **this rule moved
 * no money**: the figure beside it did not change, and whatever happened to the sale is on the
 * seller's own statement rather than hidden behind a board's arithmetic.
 */
export function countedEarnedTitle(
  earnedMinor: number,
  countedMinor: number,
  excludedMinor: number,
  definition: string,
): string {
  return (
    `Board standing counts ${countedMinor > 0 ? money(countedMinor) : "nothing"} of ` +
    `${money(earnedMinor)} earned. ${money(excludedMinor)} of that was bought from an account ` +
    `this market records as the seller's own, which earns no board credit. No money moved because ` +
    `of this: the earned figure is unchanged, and the seller's own statement shows every cent of ` +
    `it. This changes only how much weight the board leans on. Definition ${definition}.`
  );
}

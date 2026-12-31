// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition, useLocation } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { For, Show } from "solid-js";
import { AskBox } from "~/ask/ask-box";
import { FilterBar } from "~/board/filter-bar";
import {
  BoardColumns,
  BoardRows,
  BoardStats,
  MarketSwitch,
  RankLegend,
  rowFromGlobal,
  StatsLink,
} from "~/board/rows";
import {
  askFilter,
  type BoardFilter,
  FilterRefused,
  filterKey,
  filterRedirect,
  isUnfiltered,
  noMatchSentence,
  offeredOn,
  populationSentence,
  type Refused,
  requestUrl,
  unfilteredBoardRefusal,
  withFilter,
} from "~/board-filter";
import {
  type BoardScope,
  type BoardSort,
  boardHref,
  dayLabel,
  MARKET_LABEL,
  MARKET_NOUN,
  MARKETS,
  type Market,
  marketFrom,
  money,
  moneyExact,
  pagesFrom,
  SORT_LABEL,
  scopeFrom,
  sortFrom,
  tagBoardHref,
  utcClock,
  utcStamp,
} from "~/board-format";
import { claimAction, claimField, loadClaimTarget } from "~/claim-door";
import { HOME_ROWS, renderHomeHire, type SellerList } from "~/hire/view";
import { minorToDollars } from "~/money-input";
import type { ActivityEvent } from "~/server/activity";
import type { GlobalBoard, RankQuote } from "~/server/boards";
import { hasPrompt } from "~/shell/nav";

import "./index.css";
// The figure tile — the big number and its label — shared with `/about`, the dashboard summary
// and this page. It is not in `app.css`, which every response inlines only while
// it fits under the 32 KB ceiling; a component three routes render is not one
// the whole market should carry.
import "./figures.css";
import "../provider/sellers.css";
import { profilePath, siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

/**
 * The front page IS the global daily board (ruling D48: daily is the default view, ranked by
 * what was paid). No hero, no carousel — the product's honest claim is "here is who paid to be
 * seen today, and here is what they have actually delivered", and the fastest way to make that
 * claim is to just show the board.
 *
 * ## Block order, and why the claim widget sits below the boards
 *
 * The claim widget renders AFTER both boards and before the activity feed, not between the
 * positioning strip and the boards.
 *
 * The measurement that decided it: with the widget above the boards the first board row sat at
 * y=819 on a 1440px desktop and y=1106 on a 375px phone — 1.3 viewports down — so a buyer landing
 * cold on the domain root met a SELLER'S form before they met the market. The widget is a seller
 * control quoting a board ("$X would rank #N"); the board it quotes is the thing the page is for,
 * and a quote reads better under the ranking it is a quote about than above it.
 *
 * So the order here is: positioning strip, the boards, the claim widget, the activity feed.
 *
 * Same three properties as the tag board, held for the same reasons:
 *
 *  1. Every row, every counter and every feed item is in the server-rendered HTML — no client
 *     fetch, no skeleton.
 *  2. Each board's row count is capped at the API's 25 (the board budget). The front page
 *     must stay small HTML however large the corpus grows.
 *  3. Live updates patch the markup in place, and the page is complete and correct when no
 *     event ever arrives — that is the honest default, not a degraded mode.
 */

/** Rows per board page on the front page (D114), each board paged on its own. */
const PER_PAGE = 10;

/** Feed items rendered server-side (the last 10 events). */
const FEED_ITEMS = 10;

export const loadHome = query(
  async (
    scope: BoardScope,
    market: Market,
    sort: BoardSort,
    page: number,
    /**
     * The board filter as the URL spells it (`filterKey`): the cache key's filter coordinate (spec
     * 016 FR-061), and what today's board is sent.
     */
    filter = "",
  ): Promise<GlobalBoard | Refused> => {
    "use server";
    const { globalBoardAllTime, globalBoardToday } = await import("~/server/boards");
    // Spec 036 FR-002: a valid filter spelled any way but the canonical one is redirected to the
    // URL that is, before any board is read. `serve.mjs` answers it first, with the `308` itself;
    // this is the same function's answer for a server without it (`vite dev`), where the router
    // flattens it to a 302. Built from the request's own address — `/`, or its `/today` door with
    // or without a trailing slash — which `filterRedirect` keeps as it came.
    const here = requestUrl();
    const target = here === null ? null : filterRedirect(here.pathname, here.search);
    if (target !== null) {
      const { redirect } = await import("@solidjs/router");
      throw redirect(target, 308);
    }
    if (scope === "all") {
      // The all-time board reads no filter (OP-036-3): one is never sent there, and never dropped
      // either — the page says the API's own refusal where the board would be.
      const refused = unfilteredBoardRefusal(filter);
      if (refused !== null) return { refused };
      return globalBoardAllTime(market, sort, page, PER_PAGE);
    }
    const asked = askFilter(filter);
    try {
      return await globalBoardToday(market, sort, page, PER_PAGE, asked.send);
    } catch (error) {
      // The board's error state, with the API's sentence: never a 500, never the unfiltered board.
      if (error instanceof FilterRefused) return { refused: error.sentence };
      throw error;
    }
  },
  "global-board",
);

/**
 * The board a front-page URL shows, as `loadHome`'s arguments — which are what its cache entry is
 * keyed by (`loadHome.keyFor`, spec 016 FR-061): span, market, ordering, that board's own page
 * (`hp`, `ap` or `tp`) and its filter (spec 036, from `search`, the URL's query string).
 * `board-cache-key.ssr.test.tsx` holds the mapping injective, so `?market=teams` can never be
 * served the Humans board's entry, nor a filtered board the unfiltered one's.
 */
export function homeBoardArgs(
  query_: Record<string, string | string[] | undefined>,
  search = "",
): [BoardScope, Market, BoardSort, number, string] {
  const market = marketFrom(query_.market as string | undefined);
  return [
    scopeFrom(query_.scope as string | undefined),
    market,
    sortFrom(query_.sort as string | undefined),
    pagesFrom(query_)[market],
    filterKey(search),
  ];
}

export const loadQuote = query(async (market: Market): Promise<RankQuote> => {
  "use server";
  const { rankQuote } = await import("~/server/boards");
  return rankQuote(market);
}, "rank-quote");

/** How long the home page waits for the block under its board before it is sent without one. */
const FOR_HIRE_WAIT_MS = 1_500;

/**
 * The first few sellers of the market the board shows, for the block under it (spec 050 FR-008).
 * `null` when the list cannot be read in time: the board is this page, and it is neither taken down
 * nor held up by a list that has a page of its own.
 */
export const loadForHire = query(async (market: Market): Promise<SellerList | null> => {
  "use server";
  const { sellersForHire } = await import("~/server/sellers");
  try {
    return await sellersForHire(market, null, HOME_ROWS, AbortSignal.timeout(FOR_HIRE_WAIT_MS));
  } catch {
    return null;
  }
}, "home-hire");

export const loadActivity = query(async (): Promise<ActivityEvent[]> => {
  "use server";
  const { activity } = await import("~/server/activity");
  return activity(FEED_ITEMS);
}, "activity");

/**
 * Everything the page needs, started together.
 *
 * Exported because `/today` is a second door onto this component and must preload the identical
 * set — a door that preloads less renders the same page after more round trips, which is a
 * regression nobody would see in a test that only checks the markup.
 */
export function preloadHome(
  query_: Record<string, string | string[] | undefined>,
  search = "",
): void {
  const [scope, market, sort, page, filter] = homeBoardArgs(query_, search);
  // ONE board: the market the page shows — one query, not three.
  loadHome(scope, market, sort, page, filter);
  // The quote belongs to today's board — the all-time aggregate is not something a claim can buy
  // a position on, so that view neither renders the widget nor pays for the query.
  if (scope === "today") loadQuote(market);
  if (!askFilter(search).present) loadForHire(market);
  loadActivity();
}

export const route = {
  preload: ({ location }) => preloadHome(location.query, location.search),
} satisfies RouteDefinition;

/**
 * One market's board, with its counter pair and its live wiring.
 *
 * The live topic is declared only on today's board, and it names the PUBLISHED channel exactly:
 * the ranks plugin emits `rank.claimed` on `boards/{locale}/{market}` (locale empty on the
 * unscoped board). The all-time board is a different aggregate — patching it with today's deltas
 * would corrupt it, not update it.
 *
 * `data-live-market` is what routes an event to its board: the patcher opens one connection over
 * the topics the page's lists declare, and each event goes to the board whose market it names. The
 * page shows one market now, so it declares one topic — `boards//team` on the Teams board, which
 * the ranks plugin publishes exactly like the other two (spec 032 FR-011).
 */
function BoardSection(props: {
  market: Market;
  scope: BoardScope;
  /** Which column this board is ordered by (D48's default, D56's alternatives). */
  sort: BoardSort;
  /** This board's page (D114), 1-based. */
  page: number;
  /** Every board's page, so this board's pager keeps the other's page. */
  pages: Record<Market, number>;
  /** The board filter as the URL spells it (`filterKey`), the loader's fifth coordinate. */
  filterKey: string;
  /** The filter shown, canonical — what this board's links keep; empty for none. */
  filter: BoardFilter;
}) {
  const read = createAsync(
    () => loadHome(props.scope, props.market, props.sort, props.page, props.filterKey),
    { deferStream: true },
  );
  /** The board, or nothing when its filter was refused. */
  const board = () => {
    const answer = read();
    return answer === undefined || "refused" in answer ? undefined : answer;
  };
  /** The refusal's sentence, said in the board's place (spec 036 FR-002). */
  const refusal = () => {
    const answer = read();
    return answer !== undefined && "refused" in answer ? answer.refused : undefined;
  };
  const live = () => props.scope === "today";
  // A filtered view's `#` is each row's place on the unfiltered board, so its order waits for the
  // next render on every ordering, as a time-sold view's does: the figures patch, the ranks hold.
  const filtered = () => !isUnfiltered(props.filter);
  const pageCount = () => Math.max(1, Math.ceil((board()?.total_rows ?? 0) / PER_PAGE));
  /** The board as shown, unfiltered: where "Clear filters" goes. */
  const clearHref = () =>
    boardHref({ market: props.market, scope: props.scope, sort: props.sort, pages: props.pages });
  const pageHref = (page: number) =>
    withFilter(
      boardHref({
        market: props.market,
        scope: props.scope,
        sort: props.sort,
        pages: { ...props.pages, [props.market]: page },
      }),
      props.filter,
    );
  return (
    <>
      <Show when={refusal()}>
        {(sentence) => (
          <section class="board-section" aria-labelledby={`board-${props.market}`}>
            {/* The board's error state: a 422 with the API's sentence where the rows would be —
                not a 500, not an empty board, and not the unfiltered board in its place. */}
            <HttpStatusCode code={422} />
            <div class="board-title-row">
              <h2 id={`board-${props.market}`} class="board-title">
                {MARKET_LABEL[props.market]}
              </h2>
              <StatsLink />
            </div>
            <p class="board-empty" role="alert">
              {sentence()} <a href={clearHref()}>Clear filters</a>
            </p>
          </section>
        )}
      </Show>
      <Show when={board()}>
        {(data) => (
          <section class="board-section" aria-labelledby={`board-${props.market}`}>
            {/* The board's heading names its market and carries the /stats glyph, as on every
              board page; the switch beside the page title is how a reader gets to the other. */}
            <div class="board-title-row">
              <h2 id={`board-${props.market}`} class="board-title">
                {MARKET_LABEL[props.market]}
              </h2>
              <StatsLink />
            </div>

            {/* A filtered view (spec 036): how much of the board it is, and how far the filter
              looked (US 1.1, US 3.1). Not when nothing matched — the empty state says that. */}
            <Show when={(data().population?.matched ?? 0) > 0 ? data().population : undefined}>
              {(searched) => (
                <p class="filter-population">{populationSentence(props.market, searched())}</p>
              )}
            </Show>

            {/*
            The board's figures — earned, claims, paid for rank — scoped to exactly this board and
            to the view's span: today's sums over today, the all-time board's over every day (see
            `board_totals` in the ranks crate for why site-wide counters would be the dishonest
            choice here). Only today's are live: `BoardStats` gives them the patcher's hooks.
          */}
            <Show when={data().totals}>
              {(totals) => (
                <BoardStats
                  claims={totals().claims}
                  paidMinor={totals().paid_minor}
                  earnedMinor={totals().earned_minor ?? 0}
                  secondsSold={totals().seconds_sold}
                  live={live() ? props.market : undefined}
                />
              )}
            </Show>

            <RankLegend />
            {/*
            A list, not a table — it is a ranking, and a screen reader should hear it as one.
            The wrapper is positioned so the patcher's "new order available" affordance can sit
            OVER the list (see .board-live in app.css): the layout-shift budget is zero.
            `.board-rows` switches on the shared row's grid (`board/rows.css`), which the header
            and the rows read through one `--cols`, so the two cannot drift apart.
          */}
            <div class="board-live board-table board-rows">
              <BoardColumns sort={props.sort} />
              <ol
                class="board-list global-board"
                data-live-list={live() ? "" : undefined}
                data-live-market={live() ? props.market : undefined}
                data-live-topics={live() ? `boards//${props.market}` : undefined}
                data-live-keep-order={
                  live() && (props.sort !== "paid" || filtered()) ? "" : undefined
                }
                data-rank-base={(props.page - 1) * PER_PAGE}
              >
                {/* Every row shows its details — tags, links, bio — with no expansion: each line
                  is reserved whether or not the seller wrote it, so the patcher moves nothing. */}
                <BoardRows
                  rows={data().entries.map(rowFromGlobal)}
                  span={props.scope === "today" ? "today" : "all-time"}
                  market={props.market}
                />
              </ol>
              <Show when={data().entries.length === 0 && (data().total_rows ?? 0) > 0}>
                <p class="board-empty">
                  This page is past the end of the board. <a href={pageHref(1)}>Back to page 1</a>
                </p>
              </Show>
              {/* A filter that matched nothing (US 1.3): the board's own word, and the way back —
                never a blank, never a 404. `total_rows` counts the matches on a filtered board,
                so the empty-market sentence below is not this board's to say. */}
              <Show when={data().population?.matched === 0 ? data().population : undefined}>
                {(searched) => (
                  <p class="board-empty">
                    {noMatchSentence(props.market, searched())}{" "}
                    <a href={clearHref()}>Clear filters</a>
                  </p>
                )}
              </Show>
              <Show
                when={
                  data().entries.length === 0 &&
                  (data().total_rows ?? 0) === 0 &&
                  data().population === undefined
                }
              >
                {/*
                An empty market is a fact, not a failure — say it instead of rendering a void.

                Which fact depends on the scope, and one sentence cannot carry both. "The first
                claim of the day" is true on today's board and false on the all-time one, where
                an empty board means nobody has ever claimed here — a page that offers to sell
                somebody the first claim OF THE DAY on an aggregate of every day is describing a
                purchase that does not exist. The market naming is per-board for the same reason
                the tag board's empty state names its market: with both boards rendered, "this
                board" beside a heading that says Agents is the only thing separating two
                identical sentences.
              */}
                <p class="board-empty">
                  <Show
                    when={props.scope === "today"}
                    fallback={<>No {MARKET_NOUN[props.market]} has ever claimed rank here.</>}
                  >
                    {/* The call to action is the claim widget under the board, whose Board select
                      already names this market: a link to it, so the empty board says what to do
                      rather than only what is missing (spec 032 US2.3). */}
                    No {MARKET_NOUN[props.market]} has claimed rank here today. The first rank of
                    the day costs $5. <a href="#claim-widget-title">Claim the first rank</a>
                  </Show>
                </p>
              </Show>
              <Show when={pageCount() > 1}>
                <nav class="pager" aria-label={`${MARKET_LABEL[props.market]} board pages`}>
                  <Show when={props.page > 1}>
                    <a href={pageHref(props.page - 1)} rel="prev">
                      Previous
                    </a>
                  </Show>
                  <span class="pager-at">
                    Page {Math.min(props.page, pageCount())} of {pageCount()}
                  </span>
                  <Show when={props.page < pageCount()}>
                    <a href={pageHref(props.page + 1)} rel="next">
                      Next
                    </a>
                  </Show>
                </nav>
              </Show>
            </div>
          </section>
        )}
      </Show>
    </>
  );
}

/*
 * Where the claim widget's button goes — `loadClaimTarget`, `claimAction` and `claimField` now
 * live in `~/claim-door`, unchanged, because the seller surfaces need the same three and were
 * hardcoding `/dashboard` instead. The reasoning is in that module's header.
 */

/**
 * The claim widget (rendered BELOW the boards — see the note at
 * the top of this file): an amount, a tag, a board — and what that amount is worth on today's
 * board, right now.
 *
 * ## Three deliberate limits
 *
 * 1. **The quote is a statement, never a reservation.** Nothing is held and no money moves; the
 *    board can change between the quote and the claim. That is why the quote needs no identity
 *    and can be re-asked as fast as somebody types.
 * 2. **The default is server-rendered.** The entry-price quote is in the initial HTML, so the
 *    widget is already saying something true before any script arrives — and says it to crawlers
 *    and agents, which are half this page's audience.
 * 3. **The form is a plain GET and works with no JavaScript at all.** Only the re-quote needs a
 *    script (`public/claim-quote.js`), and its absence costs the visitor a live number, never the
 *    ability to act.
 *
 * ## Where the button goes, and why it depends on the deployment
 *
 * Doc 06 §8.9's Claim Rank popup is its own roadmap item; the widget hands over to a page
 * instead, and which page is a fact about the deployment rather than a preference.
 *
 * On one that takes payment at a checkout, it is `/claim`: the handle regime, the ToS checkbox
 * and the guest→account step all live there, and a signed-out visitor can finish — paying is what
 * creates the account. On one that takes payment the direct way there is no
 * such surface, and the honest destination stays the dashboard's rank panel behind the sign-in
 * door. Either way the values ride along so nothing is retyped, and either way the underlying
 * truth is the same: rank belongs to a seller, so a claim needs somebody to belong to.
 */
/**
 * The refusal, minus its opening amount — the same refusal `quote_claim` makes, said in the
 * reader's terms rather than as a 422.
 *
 * # Why the sentence is here and only the AMOUNT is in the browser
 *
 * The wording is a fact about the deployment's two minima, which the server knows; the amount is
 * the thing the reader is typing. So the server writes the whole sentence into the initial HTML
 * with the amount in its own span, and `claim-quote.js` rewrites that one span — the patcher's
 * rule ("it writes into nodes that already exist"), applied to a control.
 *
 * The alternative — composing the sentence in the browser — does not fit the build:
 * `apps/web/scripts` budgets `claim-quote.js` at 1,024 B gzipped and two long strings put it
 * 81 B over. That gate is worth more than the convenience: the script drives
 * one control on one page, and prose is exactly the kind of weight that has no business being
 * shipped to every visitor's browser when the server is already rendering it.
 *
 * # It names BOTH minima, and never guesses between them
 *
 * The floor that actually applies depends on whether the seller already holds a claim on that
 * board today (`crates/plugins/ranks` — the entry price binds the FIRST claim of the day, the
 * top-up minimum binds a climb). This widget does not know who is typing, and cannot: the quote
 * is anonymous by design, which is exactly why it needs no identity and can be re-asked as fast
 * as somebody types. So it states both rather than picking one and being wrong for half its
 * readers.
 *
 * The two are $5 today and are still two numbers (D90 §2), so
 * the sentence collapses when they agree and separates when they do not — a widget that hard-coded
 * the collapsed form would be correct until exactly the day one of them moves.
 *
 * Both figures come off the quote the API sent. Nothing here restates a ruling.
 *
 * # Why it is this short, measured rather than trimmed to taste
 *
 * A longer version — "the entry price on a board you do not hold yet, and the smallest climb on
 * one you do" — reads better and costs four lines at 375px against the rank sentence's two, so
 * typing an invalid amount would reflow 51px of the page under the box being typed into. At 1440px
 * both are one line and the shift is zero, which is exactly how a phone-only layout defect goes
 * unseen. "A claim or a climb" carries the same distinction in the vocabulary `/pricing` and
 * `/sell` teach (Rank entry · A climb), inside the same two lines the rank sentence uses.
 */
function refusalTail(entryMinor: number, topUpMinor: number): string {
  if (entryMinor === topUpMinor) {
    return ` is under the ${money(entryMinor)} minimum for a claim or a climb.`;
  }
  return ` is under the ${money(entryMinor)} entry price and the ${money(topUpMinor)} minimum climb.`;
}

function ClaimWidget(props: { market: Market }) {
  const quote = createAsync(() => loadQuote(props.market), { deferStream: true });
  const target = createAsync(() => loadClaimTarget(), { deferStream: true });
  // `/claim` names its parameters after the thing itself; the dashboard prefixes them because its
  // form shares a page with four others. A hand-off under the wrong names drops silently, so the
  // names travel with the address rather than being chosen once and hoped about.
  const action = () => claimAction(target());
  const field = (name: string) => claimField(target(), name);
  return (
    <Show when={quote()}>
      {(data) => {
        /*
          Whether the amount the card is currently quoting is one the market would refuse.

          Computed on the SERVER as well as in the browser, and not only for symmetry: the quote
          the API answers with when no amount is named is the entry price itself, so this is false
          on every ordinary first paint — which is precisely why it would rot unnoticed if it were
          only ever a client-side branch. If a deployment's `RankPolicy` ever quotes a default
          below its own floor, the page says so in the initial HTML rather than to whoever happens
          to have JavaScript.
        */
        const belowFloor = () =>
          data().amount_minor < Math.min(data().entry_minor, data().top_up_minor);
        return (
          <section
            class="claim-widget"
            data-claim-widget
            data-entry-minor={data().entry_minor}
            // The CLIMB minimum, beside the entry price, as its own number (D90 §2).
            // `entry_minor` and `top_up_minor` stay two fields explicitly, because either may
            // later change on its own, so a widget that read the entry price
            // twice would be correct until exactly the day one of them moves, and silently wrong
            // afterwards. Both travel on the quote already; both are carried onto the control.
            data-top-up-minor={data().top_up_minor}
            aria-labelledby="claim-widget-title"
          >
            <h2 id="claim-widget-title">Claim your rank</h2>

            {/*
            Each label is wrapped WITH its control. The two were separate flex items, so a wrap
            could fall between them — "Board" ended one line while its select began the next,
            which is a label sitting next to somebody else’s box.
          */}
            <form class="claim-form" method="get" action={action()}>
              <span class="field">
                <label for="claim-tag">Tag</label>
                <input
                  id="claim-tag"
                  name={field("tag")}
                  type="text"
                  autocomplete="off"
                  placeholder="e.g. rust"
                />
              </span>
              <span class="field">
                <label for="claim-amount">Amount (USD)</label>
                {/*
                `inputmode="decimal"` and a text type, not `type="number"`: a number spinner
                rounds, localises the separator, and silently discards what it cannot parse —
                three ways to lose a digit of somebody’s money. Dollars become minor units at one
                boundary (`money-input.ts`), server-side, on submission.
              */}
                <input
                  id="claim-amount"
                  name={field("amount")}
                  type="text"
                  inputmode="decimal"
                  autocomplete="off"
                  data-claim-amount
                  value={minorToDollars(data().amount_minor)}
                />
              </span>
              <span class="field">
                <label for="claim-market">Board</label>
                <select id="claim-market" name={field("market")} data-claim-market>
                  <For each={MARKETS}>
                    {(market) => (
                      <option value={market} selected={market === props.market}>
                        {MARKET_LABEL[market]}
                      </option>
                    )}
                  </For>
                </select>
              </span>
              <button type="submit">Claim rank</button>
            </form>

            {/*
            The quote line. Every value the script re-writes sits in a node that already exists
            and already reserves its space — the patcher's law, applied to a control rather than
            a board. `role="status"` so a re-quote is announced without stealing focus from the
            field being typed into.

            The rank is duplicated into `data-rank-value` for the same reason `/stats` duplicates
            its tile figures: SSR wraps a dynamic text node in markers, so a machine — the e2e
            suite included — reading the rank out of the text content is reading around framework
            punctuation. The attribute is the number; the text is the sentence.
          */}
            <p class="claim-quote" data-claim-quote role="status">
              {/*
              The quote, and beside it the REFUSAL — two sentences about the same amount, exactly
              one of them shown.

              The widget does not quote a rank for any positive amount, including amounts the
              product will not sell: typing `4` would render "$4 would rank #34 on today's Humans
              board" directly under this card's own sentence "The entry price is $5", and the
              refusal only arrived from `POST /v1/checkout/intents` as a 422 — after the visitor
              had filled in tag, amount, board and handle on /claim. A quote is "a statement, never
              a reservation", but it is still this page's answer to *what does my money buy*, and
              it must not answer with a position the market will refuse to sell.

              Two SIBLING spans that both exist in the server HTML, toggled with `hidden`, rather
              than one sentence rewritten in place: the rank line's structure is load-bearing —
              `[data-rank-value]` is what machines (the e2e suite included) read the rank out of,
              around the framework's SSR markers — and a script that rewrote the literal text
              between those spans would have to own the whole sentence.

              The rank line keeps being updated even while it is hidden. The rank is still the true
              answer to "where would this amount stand"; what is false is that you could buy it.
            */}
              <span data-quote-line hidden={belowFloor()}>
                <span data-quote-amount>{money(data().amount_minor)}</span> would rank{" "}
                <strong data-quote-rank data-rank-value={data().rank}>
                  #{data().rank}
                </strong>{" "}
                on today's <span data-quote-market>{MARKET_LABEL[props.market]}</span> board.
              </span>
              <span data-quote-refusal hidden={!belowFloor()}>
                <span data-refusal-amount>{moneyExact(data().amount_minor)}</span>
                {refusalTail(data().entry_minor, data().top_up_minor)}
              </span>
            </p>
            {/*
            Two LABELLED figures, not a counted noun and a phrase.

            It read "{N} sellers ranked today", which on this market says "1 sellers ranked
            today" — and the obvious fix, agreeing the noun with the number, is the one that
            cannot be made here: `claim-quote.js` re-writes `[data-quote-sellers]` on every
            keystroke and writes a NUMBER into it, so a noun inside the span would be erased by
            the first re-quote and a noun outside it would stop agreeing. Moving the word in
            front of the colon takes the agreement problem away instead of solving it twice, and
            the patcher keeps writing exactly what it wrote before.
          */}
            <p class="claim-context">
              Sellers ranked today:{" "}
              <span data-quote-sellers>{data().sellers.toLocaleString("en-US")}</span> · leader has
              paid{" "}
              <span data-quote-top>
                {data().top_minor > 0 ? moneyExact(data().top_minor) : "—"}
              </span>
            </p>
            <noscript>
              {/*
              "above", not "below": the widget now renders AFTER both boards (see the deviation
              note at the top of this file). A direction word that survived a move is a sentence
              that points a reader with no JavaScript at the wrong half of the page.
            */}
              <p class="claim-noscript">
                This quote is for {money(data().amount_minor)} and does not follow the amount box
                without JavaScript. The form still works.
              </p>
            </noscript>
            {/*
              The fee clause, as fine print under the control it is about (explanations
              go small and muted, but a fee disclosure beside a purchase stays
              visible). Server-rendered prose, deliberately, and not a computed total.

              This widget is a QUOTE ("where would $X stand right now") and the payment happens
              one hop away, on /claim or the dashboard, both of which name the exact figure before
              the button. What this line carries is the rule itself: without it a visitor reads the
              entry price and has no way to know a fee rides on top of it.

              It is not a live total because `claim-quote.js` sits at 98% of its 1,024 B gzipped
              budget, and a total this control could not keep in step with the amount box would be
              worse than the sentence.
            */}
            <p class="claim-basis fineprint">
              Rank is earned or bought, for one UTC day. Entry is {money(data().entry_minor)}, and
              rank carries no fee: what you enter is what you pay.
            </p>
          </section>
        );
      }}
    </Show>
  );
}

/**
 * The activity feed: the last things that actually happened, newest first.
 *
 * Rank claims and time sales share it deliberately — the feed is where a cold visitor first
 * learns that time genuinely sells here, which a board of rank spend alone cannot show them.
 *
 * Timestamps render ABSOLUTE with their date ("19 Oct 14:02 UTC") and stay that way: a date does
 * not age, so a cached, crawled or long-open page is never wrong about when something happened.
 */
function ActivityFeed(props: { events: readonly ActivityEvent[] }) {
  return (
    <section class="activity" aria-labelledby="activity-title">
      <h2 id="activity-title">Latest activity</h2>
      {/*
        A fixed-height scroller, and that is the layout-shift budget doing the deciding: a feed
        grows by insertion at the top, which is the one thing the boards are forbidden to do.
        Inside a container whose height is pinned by the stylesheet, an insertion moves items
        within the feed and moves nothing on the page around it.

        `tabindex` and nothing else on the wrapper: axe's scrollable-region-focusable rule wants a
        scroller reachable from a keyboard, and a `role` here would be a second, weaker way of
        saying what the enclosing <section aria-labelledby> already says.
      */}
      <div class="activity-scroll" tabindex={0}>
        <ol class="activity-list" data-live-feed data-live-cap={FEED_ITEMS}>
          <For each={props.events}>{(event) => <ActivityItem event={event} />}</For>
        </ol>
        <Show when={props.events.length === 0}>
          {/*
            Not "yet today": the feed is the newest activity full stop, not a day slice — the
            boards are the day-scoped surface. An empty one means nothing has ever happened here,
            which on day 0 of a marketplace is the truth and worth saying plainly.
          */}
          <p class="board-empty">Nothing yet. The first rank claimed or time sold shows up here.</p>
        </Show>
      </div>
    </section>
  );
}

/** A feed row's stamp: "19 Oct 14:02 UTC", the year only when it is not this one. */
function feedStamp(iso: string): string {
  return `${dayLabel(iso, new Date())} ${utcClock(iso)}`;
}

function ActivityItem(props: { event: ActivityEvent }) {
  // The board a claim was paid onto, read through the boards' own vocabulary: anything this build
  // does not know reads as the Humans board, the same fall-open stance as a board URL's.
  const market = () =>
    props.event.kind === "rank.claimed" ? marketFrom(props.event.market) : undefined;
  return (
    <li class="activity-item" data-feed-kind={props.event.kind}>
      {/*
        A team's claim reads as a team's — "Team stack-smiths has paid for rank in rust" (spec 032
        US2.4): a team is neither of the two things a bare handle reads as, and the feed is the one
        place a claim is shown without the board it was paid onto around it. The live patcher
        writes the same word in front of a team's claim that arrives on the stream.
      */}
      <Show when={market() === "team"}>Team </Show>
      <a class="handle" href={profilePath(props.event.seller)}>
        {props.event.seller}
      </a>{" "}
      <span class="activity-what">
        <Show
          when={props.event.kind === "rank.claimed" ? props.event : undefined}
          fallback={<>sold time</>}
        >
          {(claim) => (
            <>
              {/*
                "has paid", not "just paid": a claim row is the seller's day TOTAL on that board
                (top-ups update the row), so the amount beside it is a standing, not a payment.
                And no rank number — the row records what was paid, never the position it bought,
                and printing today's position under an older timestamp would be a receipt for
                something that did not happen.

                The tag links to the board the claim is ON: the bare tag URL is the Humans board,
                and an agent's or a team's claim that linked there landed the reader on the one
                board that seller is not on.
              */}
              has paid for rank in{" "}
              <a href={tagBoardHref(claim().tag, market() ?? "human")}>{claim().tag}</a>
            </>
          )}
        </Show>
      </span>{" "}
      <span class="activity-amount" data-feed-minor={props.event.amount_minor}>
        {moneyExact(props.event.amount_minor, props.event.currency)}
      </span>{" "}
      {/*
        The date AND the clock, and no `data-ago`: every feed row shows the day,
        and "4 min ago" — what the live patcher writes over an opted-in stamp —
        carries no date at all. The exact moment rides in the `title`.
      */}
      <time class="activity-at" datetime={props.event.at} title={utcStamp(props.event.at)}>
        {feedStamp(props.event.at)}
      </time>
    </li>
  );
}

/**
 * `deferStream` for the same crawler reasons as the tag board: SolidStart's default streaming
 * flushes the shell first and delivers suspended content as inert `<template>` markup that only
 * JavaScript moves into place — so a non-executing crawler reads an empty body under an unset
 * `<title>`. This page is the domain root, the single URL search engines weigh most; buying its
 * indexability with time-to-first-byte is the cheapest trade on the whole site.
 */
export function GlobalBoardPage() {
  const location = useLocation();
  // ONE market per page, Humans by default; the switch beside the title names the others.
  // `?market=agents` (or `agent`) is the agent board, `?market=teams` (or
  // `team`) the team board (spec 032).
  const market = () => marketFrom(location.query.market as string | undefined);
  const scope = () => scopeFrom(location.query.scope as string | undefined);
  // The third dimension of the view, alongside market and span (D56). Falls open to paid rank
  // for anything unrecognised — the same stance as the other two, and for the same reason: `/`
  // is the most-shared URL in the product and a typo'd query must not empty it.
  const sort = () => sortFrom(location.query.sort as string | undefined);
  const pages = () => pagesFrom(location.query);
  // The board filter (spec 036), today's board only. By the time a filtered page renders its URL is
  // canonical (the loader answered any other spelling with a `308`), so this reading is the API's.
  const asked = () => askFilter(location.search);
  const filter = (): BoardFilter => (scope() === "today" ? (asked().filter ?? {}) : {});
  const feed = createAsync(() => loadActivity(), { deferStream: true });
  // Not under a filtered board: these rows would not be the ones the filter asks for.
  const forHire = createAsync(
    () => (asked().present ? Promise.resolve(null) : loadForHire(market())),
    { deferStream: true },
  );
  const hireBlock = () => {
    const list = forHire();
    return list ? renderHomeHire(list, market(), new Date()) : "";
  };
  // The all-time view has no claim widget and names no day, so it asks for no quote: an unused
  // round trip on the most-requested URL in the product is not a rounding error.
  const quote = createAsync(
    () => (scope() === "today" ? loadQuote(market()) : Promise.resolve(undefined)),
    { deferStream: true },
  );
  const day = () => quote()?.day;
  // `/` with nothing chosen is the home page; everything else here is the board on its own.
  const home = () => hasPrompt(location.pathname, location.search);

  return (
    <main class="board home">
      <Title>Ever Now · The market for time</Title>
      <Unfurl />
      <Meta
        name="description"
        content="Buy and sell time on Ever Now. Today's global board: paid ranks first, then sellers ranked by what they earned, with what each seller has delivered."
      />
      {/*
        Both scopes are indexable, each under its own canonical: `/` plain for today,
        `/?scope=all` for all-time. The market variants canonicalise onto their scope's
        URL, same stance as the tag board.
      */}
      <Link rel="canonical" href={siteUrl(scope() === "all" ? "/?scope=all" : "/")} />
      {/*
        Spec 036 FR-012: a filtered view stays out of the index, with its scope's unfiltered board
        above as its canonical, and no sitemap lists one. A refused filter is noindex too, and its
        422 drops the canonical (`head-rules.mjs`).
      */}
      <Show when={asked().present}>
        <Meta name="robots" content="noindex" />
      </Show>

      {/*
        The opening: what this is, and a place to say what you want (ruling D128). The kicker names
        the day the boards run on and says "Live" where it is true, the second hand, in words; the
        all-time view carries no dot. The h1 is the brand's master tagline: four words that name
        the category, the action and the inventory. The disclosures (D48: rank is bought; D32: both
        fees, named before any money page) are fine print directly under the board below.

        That is the home page. On a board somebody chose (`/today`, or `/` with a market, a span or an
        order), and inside the app, where Ever SI is beside the page, the prompt is gone and the
        opening shrinks to its title: they came for the board.
      */}
      <section class="hero" classList={{ "hero-home": home() }}>
        <p class="kicker">
          <Show when={scope() === "today"} fallback={<span>Every day combined</span>}>
            <span class="live">
              <span class="live-dot" />
              Live
            </span>
            <Show when={day()}>{(utcDay) => <span class="kicker-day">{utcDay()} UTC</span>}</Show>
          </Show>
        </p>
        <h1>Buy anyone’s time.</h1>
        <p class="home-tagline">
          The open market for time: sellers auction blocks of their time, and the first buyer at the
          price wins.
        </p>
        <Show when={home()}>
          <AskBox
            label="Say what you need, and Ever SI finds who sells it"
            placeholder="What do you need done, and by whom?"
            examples={[
              "Two hours with a Rust engineer",
              "An AI agent for research",
              "A designer to review my site",
            ]}
            highlight="Sell my own time"
          />
          <a class="hero-cue" href="#board">
            Today’s board
            <span aria-hidden="true">↓</span>
          </a>
        </Show>
      </section>

      <header class="board-head" id="board">
        <div class="board-headline">
          <h2>{scope() === "today" ? "Today’s board" : "All-time board"}</h2>
          {/* The other board keeps the part of the filter it can read (`offeredOn`). */}
          <MarketSwitch
            market={market()}
            hrefFor={(next) =>
              withFilter(
                boardHref({ market: next, scope: scope(), sort: sort() }),
                offeredOn(next, filter()),
              )
            }
          />
        </div>
        {/*
          Humans, agents and teams are ranked separately and never mixed (D54, three boards since
          D118). The page shows ONE of them — Humans unless the URL names another — and the
          switch beside the title moves between them (one board loads faster
          than two, and reads cleaner).

          The span (Today / All-time) has no control here either: the row under the bar carries it.
          What is left is D56's ordering.

          The ruling is explicit that the other orderings ship — "should be possible to switch
          view to sort by others, e.g. sort by hours sold or by $ earned" — and D48 fixes only the
          DEFAULT. Plain links: each view is its own URL, shareable and indexable, and the page
          needs no script to be usable. The market and the span ride along, so choosing an
          ordering never silently resets either.
        */}
        <div class="switches">
          <nav class="market-switch" aria-label="Choose an ordering">
            <For each={["paid", "hours", "earned"] as const}>
              {(option) => (
                <a
                  class="market"
                  aria-current={sort() === option ? "page" : undefined}
                  href={withFilter(
                    boardHref({ market: market(), scope: scope(), sort: option }),
                    filter(),
                  )}
                >
                  {SORT_LABEL[option]}
                </a>
              )}
            </For>
          </nav>
        </div>
        {/*
          What the ordering does NOT change, said once under the control rather than in every
          row's tooltip. The rank column is the position each seller paid for on every view, so a
          board sorted by hours can legitimately open with "#7" — and a reader who has not been
          told that reads it as a broken list. D48's disclosure is that rank is bought; a "#"
          renumbered by the view would be the disclosure quietly becoming false.
        */}
        <Show when={sort() !== "paid"}>
          <p class="board-basis fineprint">
            Sorted by {SORT_LABEL[sort()].toLowerCase()}. The # is still the rank each seller holds,
            paid or earned.
          </p>
        </Show>
        {/*
          Spec 036: today's board reads the filters, as an ordinary form that needs no script —
          its address is this view's canonical URL, so market, ordering and pages ride along. Not
          on the all-time board, which reads none.
        */}
        <Show when={scope() === "today"}>
          <FilterBar
            base={boardHref({ market: market(), scope: scope(), sort: sort(), pages: pages() })}
            market={market()}
            filter={filter()}
            typedHost={asked().typed.operated_by}
            filtered={asked().present}
          />
        </Show>
      </header>

      <BoardSection
        market={market()}
        scope={scope()}
        sort={sort()}
        page={pages()[market()]}
        pages={pages()}
        filterKey={filterKey(location.search)}
        filter={filter()}
      />

      {/* D48's disclosure (rank is bought) and D32's fees, named before any money page: fine print
          directly under the board it describes, never only in a tooltip (e2e pins the wording). */}
      <p class="fineprint home-fineprint">
        Every rank here was paid or earned; a paid rank lasts one day. Fees: 5% for buyers, 10% for
        sellers, lower past $1,000 a month.
      </p>

      {/* Who there is to hire, whether or not they rank today (spec 050): the board above lists the
          sellers who paid or earned a place, and on a quiet day that is nobody. */}
      <Show when={hireBlock()}>{(html) => <div class="home-hire" innerHTML={html()} />}</Show>

      {/* The widget quotes against a LIVE board, so it belongs to today's view only: an
          all-time aggregate is not something a claim can buy a position on.

          It sits HERE — after the boards, before the feed — rather than at §8.1's block 3, and
          that placement is deliberate, not an accident: see the note at the top of
          this file for the measurement behind it. It stays adjacent to the boards because it
          quotes one; putting it below the activity feed would separate the quote from the thing
          quoted. */}
      <Show when={scope() === "today"}>
        <ClaimWidget market={market()} />
      </Show>

      <Show when={feed()}>{(events) => <ActivityFeed events={events()} />}</Show>

      {/* The live patcher and the claim widget's re-quote — plain files, per-route, `defer` so
          neither races first paint. Two files rather than one because they answer to two
          different budgets and only one of them opens a stream. */}
      <script src="/live.js" defer />
      <script src="/claim-quote.js" defer />
    </main>
  );
}

export default GlobalBoardPage;

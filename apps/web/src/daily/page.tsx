// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, useLocation } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { Match, Show, Switch } from "solid-js";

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
  boardHref,
  daySpan,
  isBoardDay,
  MARKET_LABEL,
  MARKET_NOUN,
  MARKETS,
  type Market,
  marketFrom,
  marketParam,
  PAGE_PARAM,
  pageFrom,
  utcDayOf,
} from "~/board-format";
import {
  calendarView,
  DAYS_LISTED,
  DayCalendar,
  monthOfRequest,
  monthParam,
} from "~/daily/calendar";
import type { GlobalBoard } from "~/server/boards";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

/**
 * The body both daily routes render: the calendar at the top, the chosen day's
 * boards under it. `/daily` is TODAY — a static snapshot of the open day, pointing at the live front
 * page — and `/daily/{date}` is one closed day, frozen. One loader and one layout, so the calendar
 * sits in the same place on every page and a reader switches days by clicking it.
 *
 * The archive URL space is infinite and mostly garbage (typos, probes, crawlers permuting digits),
 * so a requested day is validated as a real calendar date BEFORE any board is fetched. Outcomes:
 *
 *  - not a date, or a date with no board in ANY market: a real 404, `noindex`, no canonical
 *    (spec 016 FR-023), with the calendar so the reader can pick a day that has one. The API's
 *    own 422 for a malformed date folds into the same answer.
 *  - TODAY's own URL: a 302 to `/daily`, view kept — one URL for the open day, and no frozen-day
 *    URL that changes meaning at midnight.
 *  - a past day with a board: the shown market's board as the front page draws it (D114: paid
 *    ranks, then earned ones), with the closure disclosed (D74 2.16: the midnight-UTC boundary is
 *    displayed, not assumed).
 */

/** Rows per board page — the front page's ten (D114), each market paged on its own. */
const PER_PAGE = 10;

/** What a daily URL's query says: the market narrowing, each board's page, the calendar month. */
export type DailyParams = {
  readonly market: Market;
  readonly hp: number;
  readonly ap: number;
  readonly tp: number;
  /** `?month=` when shaped like one; the page clamps it into the browsable range. */
  readonly month: string | null;
};

export function dailyParams(query_: Record<string, string | string[] | undefined>): DailyParams {
  const one = (value: string | string[] | undefined) => (Array.isArray(value) ? value[0] : value);
  return {
    market: marketFrom(one(query_.market)),
    hp: pageFrom(one(query_.hp)),
    ap: pageFrom(one(query_.ap)),
    tp: pageFrom(one(query_.tp)),
    month: monthParam(one(query_.month)),
  };
}

/**
 * A daily URL — `/daily` for today (`day` null), `/daily/{day}` otherwise — with the defaults
 * omitted: the bare URL is the canonical, and a query-string synonym of it would split it in two.
 */
export function dailyHref(day: string | null, params: DailyParams): string {
  const search = new URLSearchParams();
  const market = marketParam(params.market);
  if (market) search.set("market", market);
  for (const each of MARKETS) {
    const page = params[PAGE_PARAM[each]];
    if (page > 1) search.set(PAGE_PARAM[each], String(page));
  }
  if (params.month) search.set("month", params.month);
  const path = day === null ? "/daily" : `/daily/${encodeURIComponent(day)}`;
  const tail = search.toString();
  return tail ? `${path}?${tail}` : path;
}

/** The day the page resolved to. Discriminated so the page cannot render a half-state. */
type DayView =
  | { readonly kind: "invalid"; readonly day: string }
  | { readonly kind: "empty"; readonly day: string }
  | {
      readonly kind: "board";
      readonly day: string;
      /** Today: still taking claims. Decided on the server, whose clock says which day it is. */
      readonly open: boolean;
      /** The day as a rank tooltip names it — "today", or "on 18 Oct" (the server's year). */
      readonly span: string;
      /** The one market this page shows, and its board for the day. */
      readonly market: Market;
      readonly board: GlobalBoard;
    };

type DailyData = {
  /** "Today", computed on the server and serialized, so page and clock cannot disagree. */
  readonly today: string;
  /** The days `/v1/days` lists, newest first. */
  readonly days: readonly string[];
  /** False at the API's cap: older boards may exist before the oldest listed day. */
  readonly complete: boolean;
  readonly view: DayView;
};

/** The shown board's own page (`hp`, `ap` or `tp`). */
function pageOfMarket(params: DailyParams): number {
  return params[PAGE_PARAM[params.market]];
}

/** Rows on every page of a board: `total_rows`, or the one page an API older than paging sent. */
function rowsOn(board: GlobalBoard): number {
  return board.total_rows ?? board.entries.length;
}

/** Narrows a view to its board variant, so `<Match keyed>` can hand the page typed boards. */
function boardOf(view: DayView) {
  return view.kind === "board" ? view : undefined;
}

/**
 * Everything a daily page needs: the calendar's days and the chosen day's boards. `requested` is
 * null on `/daily` (today) and the raw path segment on `/daily/{date}`.
 */
export const loadDaily = query(
  async (requested: string | null, params: DailyParams): Promise<DailyData> => {
    "use server";
    // "Today" is decided on the server and serialized with the result: deciding it on the client
    // would use the visitor's clock, and around midnight the two disagree about which day this is.
    const now = new Date();
    const today = utcDayOf(now);
    if (requested === today) {
      const { redirect } = await import("@solidjs/router");
      // The view survives the redirect, as on the tag board: a shared `/daily/{today}?hp=2` or
      // `?market=agent` linked that view, not just the day.
      throw redirect(dailyHref(null, params), 302);
    }
    const { MalformedDayError, dayList, globalBoardForDay, globalBoardToday } = await import(
      "~/server/boards"
    );

    const viewOf = async (): Promise<DayView> => {
      const market = params.market;
      const page = pageOfMarket(params);
      if (requested === null) {
        // ONE market — the one the page shows — so one board read.
        const board = await globalBoardToday(market, "paid", page, PER_PAGE);
        return { kind: "board", day: today, open: true, span: "today", market, board };
      }
      // Garbage costs a string test, never a board fetch (the calendar's day list is the one read).
      if (!isBoardDay(requested)) return { kind: "invalid", day: requested };
      try {
        // The market the page shows. The day is a 404 only when NO market had a board, so the
        // others are asked — for one row each, in board order, stopping at the first that has
        // one — only when this one is empty: reading one market alone would 404 every day only
        // agents claimed on, and every day only teams did.
        const board = await globalBoardForDay(requested, market, page, PER_PAGE);
        if (rowsOn(board) === 0) {
          let ranked = false;
          for (const other of MARKETS) {
            if (other === market) continue;
            if (rowsOn(await globalBoardForDay(requested, other, 1, 1)) > 0) {
              ranked = true;
              break;
            }
          }
          // A day nobody ranked on has no board — and that includes every future day. 404, not an
          // empty table: an empty frozen board would assert "this day happened and was silent".
          // Counted over every page, so a page past the end of a real board is its empty page.
          if (!ranked) return { kind: "empty", day: requested };
        }
        return {
          kind: "board",
          day: requested,
          open: false,
          span: daySpan(requested, now),
          market,
          board,
        };
      } catch (error) {
        if (error instanceof MalformedDayError) return { kind: "invalid", day: requested };
        throw error;
      }
    };

    // The calendar is navigation, the board is the page: a failed day list costs the calendar its
    // links (today's still works), never the board the reader asked for.
    const [listed, view] = await Promise.all([dayList().catch(() => null), viewOf()]);
    const days = listed ?? [];
    // At the API's cap the list may stop short of the first board, so the calendar must not imply
    // the days before it had none — and an unread list implies nothing either way.
    return { today, days, complete: listed === null || days.length < DAYS_LISTED, view };
  },
  "daily",
);

/**
 * One market's board for the day: heading, counters, rank legend, rows and pager — the rows the
 * front page renders, one markup truth, but NO live wiring and no live.js: a closed day is frozen,
 * and today's is a snapshot with the live board one link away.
 */
function DayBoard(props: {
  market: Market;
  board: GlobalBoard;
  span: string;
  open: boolean;
  page: number;
  pageHref: (page: number) => string;
}) {
  const pageCount = () => Math.max(1, Math.ceil(rowsOn(props.board) / PER_PAGE));
  return (
    <section class="board-section" aria-labelledby={`board-${props.market}`}>
      <div class="board-title-row">
        <h2 id={`board-${props.market}`} class="board-title">
          {MARKET_LABEL[props.market]}
        </h2>
        <StatsLink />
      </div>

      {/* The whole board in four tiles: every rank on it, not the ten rows on this page. */}
      <Show when={props.board.totals}>
        {(totals) => (
          <BoardStats
            claims={totals().claims}
            paidMinor={totals().paid_minor}
            earnedMinor={totals().earned_minor ?? 0}
            secondsSold={totals().seconds_sold}
          />
        )}
      </Show>

      <RankLegend />
      <div class="board-table board-rows">
        <BoardColumns />
        <ol class="board-list global-board">
          <BoardRows
            rows={props.board.entries.map(rowFromGlobal)}
            span={props.span}
            // The pause marker is a fact about the seller NOW: true of today's board, and NOT
            // stamped onto a settled day, or the archive would re-write itself every time somebody
            // paused (D43). The buyer count stays on both: time sold and earned are lifetime
            // totals read now, and the denominator belongs with the numbers it divides.
            livePause={props.open}
            market={props.market}
          />
        </ol>
        <Show when={props.board.entries.length === 0}>
          <p class="board-empty">
            <Show
              when={rowsOn(props.board) > 0}
              fallback={
                // Today's board is still open, so its empty state is the front page's — what is
                // missing, what the first rank costs, and the door to it (spec 032 US2.3): the
                // front page's claim widget, on this board. A closed day is frozen (spec 016
                // FR-040), and there is nothing left to claim on it, so it states the fact only.
                <Show
                  when={props.open}
                  fallback={
                    <>
                      No {MARKET_NOUN[props.market]} ranked {props.span}.
                    </>
                  }
                >
                  No {MARKET_NOUN[props.market]} has claimed rank here today. The first rank of the
                  day costs $5.{" "}
                  <a
                    href={`${boardHref({ market: props.market, scope: "today" })}#claim-widget-title`}
                  >
                    Claim the first rank
                  </a>
                </Show>
              }
            >
              This page is past the end of the board. <a href={props.pageHref(1)}>Back to page 1</a>
            </Show>
          </p>
        </Show>
        <Show when={pageCount() > 1}>
          <nav class="pager" aria-label={`${MARKET_LABEL[props.market]} board pages`}>
            <Show when={props.page > 1}>
              <a href={props.pageHref(props.page - 1)} rel="prev">
                Previous
              </a>
            </Show>
            <span class="pager-at">
              Page {Math.min(props.page, pageCount())} of {pageCount()}
            </span>
            <Show when={props.page < pageCount()}>
              <a href={props.pageHref(props.page + 1)} rel="next">
                Next
              </a>
            </Show>
          </nav>
        </Show>
      </div>
    </section>
  );
}

/** A daily page: `day` absent on `/daily` (today), the path segment on `/daily/{date}`. */
export function DailyPage(props: { day?: string | undefined }) {
  const location = useLocation();
  const params = () => dailyParams(location.query);
  const pathDay = () => props.day ?? null;
  // `deferStream`, like every board surface: the archive exists to be indexed, and the status code
  // (or the redirect) can only reach the response line if the data is resolved before the flush.
  const data = createAsync(() => loadDaily(pathDay(), params()), { deferStream: true });

  return (
    <main class="board daily">
      <Show when={data()}>
        {(daily) => {
          const view = () => daily().view;
          const calendar = () => {
            const shown = view();
            return calendarView({
              days: daily().days,
              today: daily().today,
              selected: shown.kind === "board" ? shown.day : undefined,
              asked: params().month,
              // The shown day's month; on a 404, the month the bad URL names if it names one.
              home:
                shown.kind === "board"
                  ? shown.day.slice(0, 7)
                  : (monthOfRequest(shown.day) ?? daily().today.slice(0, 7)),
              complete: daily().complete,
            });
          };
          // This page's URL with some of its query changed; `?month=` kept unless it is the home
          // month, so paging a board does not snap the calendar back.
          const hrefWith = (change: Partial<DailyParams>) => {
            const at = calendar();
            const month = at.month.key === at.home ? null : at.month.key;
            return dailyHref(pathDay(), { ...params(), month, ...change });
          };
          return (
            <>
              {/* One line of kicker and one of title on every daily page, so the calendar under
                  them never moves as the reader clicks from day to day. */}
              <header class="board-head">
                <p class="kicker">
                  <span>Daily boards</span>
                </p>
                <div class="board-headline">
                  <h1>{view().kind === "board" ? view().day : "No board for this day"}</h1>
                  {/* ONE market per page, Humans by default; switching keeps
                      the day and the calendar's month, and starts the board at its first page. */}
                  <MarketSwitch
                    market={params().market}
                    hrefFor={(market) => hrefWith({ market, hp: 1, ap: 1, tp: 1 })}
                  />
                </div>
              </header>

              <DayCalendar view={calendar()} href={(month) => hrefWith({ month })} />

              <Switch>
                <Match when={view().kind !== "board"}>
                  <HttpStatusCode code={404} />
                  <Title>No board for this day · Ever Now</Title>
                  {/* Spec 016 FR-023: an invalid or nonexistent daily archive "MUST return a true
                      404, emit `noindex`, and emit no canonical" — status and `noindex` answer
                      different questions (the response line, and what a crawler retains).
                      `follow`, so the calendar's days stay reachable from a bad date. */}
                  <Meta name="robots" content="noindex, follow" />
                  <Meta
                    name="description"
                    content="Ever Now has no board for this day. Boards close at 00:00 UTC and every day with a rank claimed is archived: pick one from the calendar."
                  />
                  <p class="board-sub">
                    <Show
                      when={view().kind === "empty"}
                      fallback={<>“{view().day}” is not a date the archive knows how to read.</>}
                    >
                      No rank was claimed on {view().day}, so no board exists for it.
                    </Show>{" "}
                    Pick a day with a board above, or see <a href="/daily">today’s board</a>.
                  </p>
                </Match>

                <Match when={boardOf(view())} keyed>
                  {(board) => (
                    <>
                      <Show
                        when={board.open}
                        fallback={
                          <>
                            <Title>{board.day} · Daily board · Ever Now</Title>
                            <Meta
                              name="description"
                              content={`The Ever Now board for ${board.day}: who paid for rank that day, who earned it by selling, and the time each seller has sold. Frozen at 00:00 UTC.`}
                            />
                            {/* Every market, page and month variant is this one board. */}
                            <Link rel="canonical" href={siteUrl(`/daily/${board.day}`)} />
                          </>
                        }
                      >
                        <Title>Daily boards · Ever Now</Title>
                        <Unfurl />
                        <Meta
                          name="description"
                          content="Today's Ever Now boards, and a calendar of every daily board before them: one per UTC day with a rank claimed. Boards close at 00:00 UTC and are archived here permanently."
                        />
                        <Link rel="canonical" href={siteUrl("/daily")} />
                      </Show>

                      {/*
                        One line of fine print over the board (pages minimal,
                        what explains them small and muted): D48's disclosure in the front page's
                        words (rank was paid or earned), then the day's state. A closed day's is
                        D74 2.16's boundary, displayed verbatim (tests pin it): a reader must not
                        have to guess whose midnight ended this board, nor which of its numbers
                        stopped with it.
                      */}
                      <p class="day-intro fineprint">
                        Paid ranks first, then sellers ranked by what they earned{" "}
                        {board.open ? "today" : "that day"}.{" "}
                        <Show
                          when={board.open}
                          fallback={
                            <>
                              This board closed at 00:00 UTC. Time sold and Earned are each seller’s
                              totals to date.
                            </>
                          }
                        >
                          Today’s board is open until 00:00 UTC: <a href="/today">watch it live</a>.
                        </Show>
                      </p>

                      <DayBoard
                        market={board.market}
                        board={board.board}
                        span={board.span}
                        open={board.open}
                        page={pageOfMarket(params())}
                        pageHref={(page) => hrefWith({ [PAGE_PARAM[board.market]]: page })}
                      />
                    </>
                  )}
                </Match>
              </Switch>
            </>
          );
        }}
      </Show>
    </main>
  );
}

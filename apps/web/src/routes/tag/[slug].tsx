// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition, useLocation } from "@solidjs/router";
import { HttpStatusCode } from "@solidjs/start";
import { For, Match, Show, Switch } from "solid-js";
import { FilterBar } from "~/board/filter-bar";
// The ONE board row every board renders (`~/board/rows`), so a seller reads the same here as on
// the front page and the daily boards. It brings its own sheet, `board/rows.css`.
import {
  BoardColumns,
  BoardRows,
  BoardStats,
  MarketSwitch,
  RankLegend,
  rowFromTag,
  StatsLink,
  tipMomentsHtml,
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
  requestSearch,
  withFilter,
} from "~/board-filter";
import {
  type BoardSort,
  countOf,
  MARKET_LABEL,
  MARKET_NOUN,
  MARKETS,
  type Market,
  marketFrom,
  marketParam,
  PAGE_PARAM,
  pagesFrom,
  SORT_LABEL,
  sortFrom,
} from "~/board-format";
import { claimHref, loadClaimTarget } from "~/claim-door";
import type { Board } from "~/server/board";
// This page's own rules: the market sections' headings. Rules only this route uses stay out of
// `app.css`, which is inlined into every response only while it fits under a 32 KB ceiling.
import "./tag.css";
import { siteUrl } from "~/site-origin";

/**
 * A tag board: who is ranked on this tag today, highest claim first — Humans, Agents or Teams, one
 * market per page.
 *
 * This is the page the performance budget is written about — the busiest page in the product, and
 * the one a search engine indexes. Three properties it must hold, and which the Lighthouse and SEO
 * checks verify against the 100k-row seeded corpus rather than a fixture:
 *
 *  1. Every row is in the server-rendered HTML. No client fetch, no loading skeleton, nothing that
 *     depends on JavaScript to become readable.
 *  2. The row count is capped. A tag with 3,500 claims must not emit 3,500 rows: an unbounded list
 *     is how a fast page becomes a megabyte of HTML at scale, which is invisible on an empty
 *     database and fatal on a real one. Each market shows ten rows a page, with a pager, like the
 *     front page and the daily boards (every board looks and works the same).
 *  3. Live updates patch this markup in place. They never re-render it, and they never shift it.
 */

/**
 * How many rows each market's board renders per page — the front page's and the daily boards' ten.
 *
 * Deliberately small and deliberately a constant: the cap is the difference between a page that
 * stays fast as the corpus grows and one that quietly does not.
 */
const PER_PAGE = 10;

/**
 * How deep the pager reaches: the tag board API's own ceiling on one read (`MAX_LIMIT` in
 * `crates/api/src/board.rs`). The API has no offset, so page N is read as the top N×10 and cut
 * here; a board with more rows than this says so on its last page rather than ending silently.
 */
const MAX_ROWS = 100;

/** One market's board as this page shows it: the page's rows, and how many the pager can reach. */
type PagedBoard = Board & {
  /** This board's page, 1-based (`?hp` / `?ap` / `?tp`). */
  readonly page: number;
  /** Rows the pager can reach: the board's size, up to `MAX_ROWS`. */
  readonly reachable: number;
};

/**
 * The one market's board this page shows for a tag (one market per page).
 * `board` is `null` when nobody holds rank in that market today — the tag itself is claimed (or
 * the page would be the unclaimed 404), just not in this market.
 */
type TagBoards = {
  /** The canonical tag, as the API echoed it. */
  readonly tag: string;
  readonly market: Market;
  readonly board: PagedBoard | null;
  /**
   * The OTHER markets that hold rank on this tag today — read only when the shown one holds none,
   * and empty otherwise. The empty board names them, because a reader arriving from a count that
   * spans every board (search's "3 ranks claimed today") lands on the Humans board by default, and
   * "no human has claimed rank here" beside that count reads as a contradiction unless the page
   * says where the three are.
   */
  readonly held: readonly Market[];
  /** The filter the board was narrowed by, canonical, as the API echoed it; empty for none. */
  readonly filter: BoardFilter;
  /**
   * The API's sentence when it refused the filter (spec 036 FR-002, FR-003) — the board's error
   * state, said in the board's place. `null` when it answered.
   */
  readonly refusal: string | null;
};

/** Each board's page: `hp`, `ap` and `tp`, as on the front page (`PAGE_PARAM`). */
type Pages = Readonly<Record<Market, number>>;

/** Every board at its first page: where a new market or a new ordering starts. */
const FIRST_PAGES: Pages = { human: 1, agent: 1, team: 1 };

/**
 * This board's URL for an ordering, each board's page and the market narrowing, with every
 * default left out — the bare `/tag/{tag}` is the canonical, and a query-string synonym of it
 * would split it in two.
 */
export function tagHref(
  tag: string,
  sort: BoardSort,
  pages: Pages,
  market: Market = "human",
): string {
  const params = new URLSearchParams();
  const named = marketParam(market);
  if (named) params.set("market", named);
  if (sort !== "paid") params.set("sort", sort);
  for (const each of MARKETS) {
    if (pages[each] > 1) params.set(PAGE_PARAM[each], String(pages[each]));
  }
  const query_ = params.toString();
  return `/tag/${encodeURIComponent(tag)}${query_ ? `?${query_}` : ""}`;
}

/**
 * One page of a board read as its top `page × PER_PAGE` rows. A filtered board pages over the
 * rows that matched, not over the whole board's claims (spec 036 FR-010).
 */
function pageOf(board: Board | null, page: number): PagedBoard | null {
  if (board === null) return null;
  const start = (page - 1) * PER_PAGE;
  return {
    ...board,
    entries: board.entries.slice(start, start + PER_PAGE),
    page,
    reachable: Math.min(board.population?.matched ?? board.totalClaims, MAX_ROWS),
  };
}

/**
 * The tag board's loader. Exported for `board-cache-key.ssr.test.tsx`, which holds its cache key
 * (`loadBoards.keyFor`, spec 016 FR-061) injective over the views a URL can name.
 */
export const loadBoards = query(
  async (
    slug: string,
    sort: BoardSort,
    pages: Pages,
    market: Market,
    /**
     * The board filter as the URL spells it (`filterKey`): the cache key's filter coordinate (spec
     * 016 FR-061), and what is sent to the API.
     */
    filter = "",
  ): Promise<TagBoards | null> => {
    "use server";
    const { boardForTag } = await import("~/server/board");
    const { redirect } = await import("@solidjs/router");
    // The board filter (spec 036), read the way the API reads it. A refused one is sent as typed,
    // so the sentence on the page is the API's own.
    const asked = askFilter(filter);
    // ONE market's board — the one the page shows — so one read (the page
    // loads faster). `null` = nobody holds rank in that market today; the OTHER two are
    // asked only then, together and for one row each, because the tag is unclaimed — the claim
    // CTA with a 404 — only when no market holds rank on it, and because the empty board names
    // the ones that do. Only a real upstream failure throws. A page past the API's reach reads the
    // reachable top and renders as past the end.
    const depth = (page: number) => Math.min(page * PER_PAGE, MAX_ROWS);
    let board: Board | null;
    try {
      board = await boardForTag(slug, depth(pages[market]), market, sort, asked.send);
    } catch (error) {
      if (!(error instanceof FilterRefused)) throw error;
      // The board's error state, never a 500 and never the unfiltered board in silence: the
      // API refused before it read anything, so there is no board — only its sentence.
      return { tag: slug, market, board: null, held: [], filter: {}, refusal: error.sentence };
    }
    // Unfiltered: which boards hold rank here is not a question about this filter.
    const others = MARKETS.filter((each) => each !== market);
    const theirs =
      board === null
        ? await Promise.all(others.map((each) => boardForTag(slug, 1, each, sort)))
        : [];
    const tag = (board ?? theirs.find((other) => other !== null))?.tag;
    if (tag === undefined) return null;
    const held = others.filter((_, at) => theirs[at] != null);

    // One board, one URL. The API canonicalises the slug and echoes the canonical
    // name back, so a request for `/tag/Marketing` returns a board whose `tag` is `marketing` —
    // and that difference is the whole signal. A 301 rather than serving the content here, because
    // the alternative is the same board reachable under every spelling somebody types, which splits
    // its search authority across URLs that are all supposed to be the one page.
    //
    // The rule itself is NOT reimplemented in TypeScript. A second copy of "lowercase, fold, collapse
    // hyphens" would drift from the Rust one, and the drift would be silent — the redirect would send
    // a visitor to a URL the API then canonicalises differently, which is a loop.
    // The filter as the API echoed it when it answered one — the canonical form is its call.
    const narrowed: BoardFilter = board?.filters ?? asked.filter ?? {};
    if (tag !== slug) {
      // The view survives the redirect: a reader who shared `/tag/Rust?sort=earned&hp=2` or
      // `/tag/Rust?market=agent` linked that view, not just the board — and its filter, already
      // canonical, so one hop lands on the canonical URL.
      throw redirect(withFilter(tagHref(tag, sort, pages, market), narrowed), 301);
    }
    // Spec 036 FR-002: a valid filter spelled any other way than the canonical one — case, `www.`,
    // order, an empty facet — is redirected to the URL that is. `serve.mjs` answers it first, with
    // the `308` itself (the router flattens a redirect thrown here to a 302), through the same
    // function; this is its answer on a server without it (`vite dev`). After the read, because
    // the canonical URL has the canonical tag in it: the 301 above already carried the canonical
    // filter, so a slug and a filter are one hop between them.
    const target = filterRedirect(`/tag/${encodeURIComponent(tag)}`, requestSearch());
    if (target !== null) throw redirect(target, 308);
    return {
      tag,
      market,
      board: pageOf(board, pages[market]),
      held,
      filter: narrowed,
      refusal: null,
    };
  },
  "tag-board",
);

/**
 * The board a tag URL shows, as `loadBoards`' arguments — the coordinates of its cache entry. The
 * route's preload reads them here, and so does the cache-key test. `search` is the URL's query
 * string, whose board filter is the fifth coordinate (spec 036, FR-061's "normalized filter").
 */
export function tagBoardArgs(
  slug: string,
  query_: Record<string, string | string[] | undefined>,
  search = "",
): [string, BoardSort, Pages, Market, string] {
  return [
    slug,
    sortFrom(query_.sort as string | undefined),
    pagesFrom(query_),
    marketFrom(query_.market as string | undefined),
    filterKey(search),
  ];
}

/**
 * Why this page blocks the stream instead of streaming.
 *
 * SolidStart streams by default: the shell is flushed immediately and suspended content arrives
 * afterwards, inside a `<template>` that JavaScript moves into place. That is excellent for a
 * dashboard and wrong for this page, for two reasons that only show up when you look at the raw
 * HTML:
 *
 *  1. A crawler that does not execute JavaScript sees an EMPTY body — the rows are real, but they
 *     are inert template content sitting after `</html>`.
 *  2. `<Title>` and `<Meta>` live inside the suspended subtree, so they resolve after `</head>`
 *     has already been sent. The page ships untitled.
 *
 * `deferStream` makes the response wait for the data, so the markup and its head tags are in the
 * initial HTML. It costs time-to-first-byte and buys indexability — the right trade for a page
 * whose entire distribution model is organic search.
 */

export const route = {
  // The router types a param as possibly-absent; a board with no slug is a 404, not an empty
  // string, so the fallback is explicit rather than asserted away.
  preload: ({ params, location }) => {
    // Both branches of this page carry a sell-side door, so both need the posture. One cached
    // fetch, shared with every other claim surface.
    void loadClaimTarget();
    return loadBoards(...tagBoardArgs(params.slug ?? "", location.query, location.search));
  },
} satisfies RouteDefinition;

/**
 * One market's board on this tag: its heading, its count, and its rows on the shared row.
 *
 * The list carries its `data-live-market`, so the patcher routes each event to the board whose
 * market it names (D54: never mixed). The topic names the PUBLISHED channel exactly — the ranks
 * plugin emits `rank.claimed` on `board/{tag}/{locale}/{market}`, locale empty on the unscoped
 * board, `board/rust//team` for the Teams board (spec 032 FR-011) — because a pretty alias would
 * subscribe to silence.
 */
function MarketBoard(props: {
  tag: string;
  market: Market;
  board: PagedBoard | null;
  sort: BoardSort;
  /** Every board's page, so this board's pager keeps the others where they are. */
  pages: Pages;
  /** The other markets holding rank here today, when this one holds none (`TagBoards.held`). */
  held: readonly Market[];
  /** The page's claim door, carrying this tag and this market (`~/claim-door`). */
  claimHref: string;

  /** The server's render time, for "ranked since 3 Sep" — see `dayLabel`. */
  now: Date;
  /** The board filter (spec 036), canonical; empty on the board as it always was. */
  filter: BoardFilter;
  /** The API's sentence when it refused the filter, said where the board would be. */
  refusal: string | null;
}) {
  const entries = () => props.board?.entries ?? [];
  const page = () => props.board?.page ?? 1;
  const pageCount = () => Math.max(1, Math.ceil((props.board?.reachable ?? 0) / PER_PAGE));
  const pageHref = (next: number) =>
    withFilter(
      tagHref(props.tag, props.sort, { ...props.pages, [props.market]: next }, props.market),
      props.filter,
    );
  // A filtered view (spec 036): what it searched, and the way back to the whole board — the same
  // coordinates, no filter.
  const population = () => props.board?.population;
  const filtered = () => !isUnfiltered(props.filter);
  const clearHref = () => tagHref(props.tag, props.sort, props.pages, props.market);
  return (
    <section class="board-section" aria-labelledby={`board-${props.market}`}>
      <div class="board-title-row">
        <h2 id={`board-${props.market}`} class="board-title">
          {MARKET_LABEL[props.market]}
        </h2>
        <StatsLink />
      </div>
      <Show
        when={entries().length > 0}
        fallback={
          <p class="board-empty" role={props.refusal === null ? undefined : "alert"}>
            <Switch
              fallback={
                // The shown market holds no rank here while another does (the page is the
                // unclaimed one when none does). An honest empty board, never a blank one: what is
                // missing, what the first rank costs, the door to it — and, because the reader may
                // have come from a count that spans every board, where the ranks that do exist are
                // (spec 032 US2.3).
                <>
                  No {MARKET_NOUN[props.market]} has claimed rank here today. The first rank of the
                  day costs $5. <a href={props.claimHref}>Claim the first rank</a>
                  <Show when={props.held.length > 0}>
                    {" "}
                    · Ranks claimed here today are on the{" "}
                    <For each={props.held}>
                      {(market, at) => (
                        <>
                          {at() > 0 ? " and " : ""}
                          <a href={tagHref(props.tag, props.sort, FIRST_PAGES, market)}>
                            {MARKET_LABEL[market]}
                          </a>
                        </>
                      )}
                    </For>{" "}
                    {props.held.length > 1 ? "boards" : "board"}.
                  </Show>
                </>
              }
            >
              {/* The board's error state (spec 036 FR-002, FR-003): the API refused the filter
                  before it read a row, and its sentence is the whole answer — a 422, not an
                  empty board, not the unfiltered one, and never a 500. */}
              <Match when={props.refusal}>
                {(sentence) => (
                  <>
                    <HttpStatusCode code={422} />
                    {sentence()} <a href={clearHref()}>Clear filters</a>
                  </>
                )}
              </Match>
              {/* A filter that matched nothing is a fact about this board, said in its own
                  word — never a blank and never a 404 (US 1.3). */}
              <Match when={population()?.matched === 0 ? population() : undefined}>
                {(searched) => (
                  <>
                    {noMatchSentence(props.market, searched())}{" "}
                    <a href={clearHref()}>Clear filters</a>
                  </>
                )}
              </Match>
              <Match when={(props.board?.totalClaims ?? 0) > 0}>
                This page is past the end of the board. <a href={pageHref(1)}>Back to page 1</a>
              </Match>
            </Switch>
          </p>
        }
      >
        {/* How much of the board this view is, and how far the filter looked (US 1.1, US 3.1). */}
        <Show when={population()}>
          {(searched) => (
            <p class="filter-population">
              {populationSentence(props.market, searched(), props.board?.totalClaims)}
            </p>
          )}
        </Show>
        {/*
          The board's figure as the front page's tile, under the same label. A tag board's API
          counts its ranks claimed, not its money or its time, so this board has the one tile.
          Not live: the patcher can add to the number but not fix the noun.
        */}
        <BoardStats claims={props.board?.totalClaims ?? 0} />
        <RankLegend earned={false} />
        {/*
          A list, not a table: it is a ranking, and a screen reader should hear it as one. Every
          row reserves its own height (`board/rows.css`), so a live update can change a number
          without moving anything below it — the layout-shift budget is zero, not "small". The
          wrapper is positioned so the patcher's "new order available" affordance sits OVER the
          list rather than pushing it down.
        */}
        <div class="board-live board-table board-rows">
          <BoardColumns sort={props.sort} />
          {/*
            On the time-sold and earned views the rows are not in amount order, so a claim
            patches its figure in place and the patcher leaves the order alone (D56). A filtered
            view does the same on every ordering (spec 036): it listens to the board's own topic,
            unchanged, but its `#` is each row's place on the UNFILTERED board, which a re-sort
            here could only renumber into ranks nobody holds. Its figures patch; its rows and
            ranks wait for the next render, as does a row that stops matching.
          */}
          <ol
            class="board-list"
            data-live-list
            data-live-market={props.market}
            data-live-topics={`board/${props.tag}//${props.market}`}
            data-live-keep-order={props.sort === "paid" && !filtered() ? undefined : ""}
            data-rank-base={(page() - 1) * PER_PAGE}
          >
            {/*
              Every row here is a paid claim (D48), so every badge is `$` and its tooltip says
              what was paid for this tag today, then the two moments this board knows: when the
              seller last claimed (re-timed live, `data-ago`) and since when they have ranked
              here (a date, which does not age). The tags line lists the seller's OTHER boards
              today — every row on this page ranks on this one.
            */}
            <BoardRows
              rows={entries().map((entry) => rowFromTag(entry, props.tag))}
              span={`on ${props.tag} today`}
              tipExtra={(row) => tipMomentsHtml(row, props.now)}
              market={props.market}
            />
          </ol>
        </div>
      </Show>
      <Show when={pageCount() > 1}>
        <nav class="pager" aria-label={`${MARKET_LABEL[props.market]} board pages`}>
          <Show when={page() > 1}>
            <a href={pageHref(page() - 1)} rel="prev">
              Previous
            </a>
          </Show>
          <span class="pager-at">
            Page {Math.min(page(), pageCount())} of {pageCount()}
            <Show when={(props.board?.totalClaims ?? 0) > MAX_ROWS}> (top {MAX_ROWS} listed)</Show>
          </span>
          <Show when={page() < pageCount()}>
            <a href={pageHref(page() + 1)} rel="next">
              Next
            </a>
          </Show>
        </nav>
      </Show>
    </section>
  );
}

export default function TagBoard(props: { params: { slug: string } }) {
  const location = useLocation();
  // D56's other two orderings, as a URL dimension. Falls open to paid rank for anything
  // unrecognised — a board is a shared, truncated, typo'd link and a bad query must not turn it
  // into a dead page.
  const sort = () => sortFrom(location.query.sort as string | undefined);
  const pages = () => pagesFrom(location.query);
  // ONE market per page, Humans by default: `?market=agents` is the agent board and
  // `?market=teams` the team board, and the switch beside the title moves between them, as on the
  // front page and the daily boards (spec 032).
  const market = () => marketFrom(location.query.market as string | undefined);
  const boards = createAsync(
    () => loadBoards(...tagBoardArgs(props.params.slug ?? "", location.query, location.search)),
    { deferStream: true },
  );
  // The board filter as the reader asked for it (spec 036): any facet in the URL, even refused,
  // makes this a filtered view, which no index should keep (FR-012).
  const asked = () => askFilter(location.search);
  /** This board's URL for one ordering — from page 1, since a new order is a new list. */
  const href = (tag: string, next: BoardSort) => tagHref(tag, next, FIRST_PAGES, market());
  // Where the sell-side door on this page goes — `~/claim-door`, the same answer the home board's
  // claim widget uses. `deferStream` for the reason the board itself uses it: the href has to be
  // decided before the response streams, because a crawler reading the raw HTML reads it too.
  const target = createAsync(() => loadClaimTarget(), { deferStream: true });
  // The reference year for "ranked since 3 Sep" — a year is printed only when it is not this one.
  //
  // Read once per render rather than per row, and it is the SERVER's clock: this route is
  // runtime-free (`routes-runtime.ts`), so nothing here re-runs in a browser. That is the same
  // discipline `utcDayOf` documents — a date computed on the visitor's clock names a different
  // board around midnight.
  const now = () => new Date();

  return (
    <main class="board">
      {/*
        An unclaimed tag is a SALES surface, not a dead end: the URL is real, the board
        merely has no claims today in either market — so the page says exactly that, quotes the
        entry price (D55's $5), and returns an honest 404 status so a crawler does not index an
        empty board as content. `boardForTag` distinguishes this state (`null`) from an upstream
        failure, which still throws.
      */}
      <Show when={boards() === null}>
        <HttpStatusCode code={404} />
        <Title>{props.params.slug} · unclaimed on Ever Now</Title>
        {/*
          Spec 016 FR-022: an empty tag coordinate "MUST return a true 404 claim/mint surface,
          emit `noindex`, and emit no canonical". `noindex` governs the index; it does not silence
          a preview — the description below is what a chat client unfurls, and `follow` keeps the
          claim door and `/tags` crawlable from here. Held by `e2e/error-surfaces.spec.ts`.
        */}
        <Meta name="robots" content="noindex, follow" />
        <Meta
          name="description"
          content={`Nobody has claimed the ${props.params.slug} board on Ever Now today. The first claim of the day costs $5 and creates it.`}
        />
        <header class="board-head">
          <p class="kicker">Tag board</p>
          <h1>{props.params.slug}</h1>
          <p class="board-sub">Nobody holds rank on {props.params.slug} today.</p>
          <p class="board-basis">
            The first rank of the day costs $5 and creates this board.{" "}
            {/*
              The sell-side door, identical to the claimed branch below, carrying THIS slug so the
              claim form does not ask the seller to retype the board they are looking at. The
              address is `~/claim-door`'s, not a literal: where payment is taken at a checkout,
              the dashboard would answer 401.
            */}
            <a href={claimHref(target(), props.params.slug, market())} data-claim-cta>
              Claim this board
            </a>
          </p>
          <nav class="switches" aria-label="Next steps">
            <a class="chip" href="/tags">
              Browse tags
            </a>
            <a class="chip" href="/about">
              How Ever Now works
            </a>
          </nav>
        </header>
      </Show>
      <Show when={boards()}>
        {(data) => {
          // The sell-side door, once for the page: the header's link and an empty board's call to
          // action are one destination, carrying the tag and the board the reader is looking at.
          const cta = () => claimHref(target(), data().tag, data().market);
          return (
            <>
              <Title>{data().tag} · Top ranked on Ever Now</Title>
              {/*
              The description is what a search result is made of, so it carries the same counted
              noun the page does ("1 ranks" in a SERP is the first thing a stranger reads about
              this market): the ranks claimed in the market this page shows.
            */}
              {/* Not on a refused filter: no board was read, so there is no count to state. */}
              <Show when={data().refusal === null}>
                <Meta
                  name="description"
                  content={`Who ranks highest on ${data().tag} today, and what each seller has actually sold and earned. ${countOf(data().board?.totalClaims ?? 0, "rank")} claimed so far. Buy their time on Ever Now.`}
                />
              </Show>
              <Link rel="canonical" href={siteUrl(`/tag/${data().tag}`)} />
              {/*
                Spec 036 FR-012: a filtered view is a view of THIS board, never a page of its own —
                out of the index, with the unfiltered board above as its canonical, and in no
                sitemap (the tag sitemap lists bare `/tag/{tag}` URLs only). A refused filter is
                noindex too; its 422 already drops the canonical (`head-rules.mjs`).
              */}
              <Show when={asked().present}>
                <Meta name="robots" content="noindex" />
              </Show>
              {/* The unfurl (share plugin): today's top three, from the same board this page renders. */}
              <Meta
                property="og:image"
                content={siteUrl(`/og/tag/${encodeURIComponent(data().tag)}.png`)}
              />
              <Meta name="twitter:card" content="summary_large_image" />

              <header class="board-head">
                <p class="kicker">
                  <span class="live">
                    <span class="live-dot" />
                    Live
                  </span>
                  <span>Tag board</span>
                </p>
                <div class="board-headline">
                  <h1>{data().tag}</h1>
                  {/* Every other board keeps the filter it can read: rate and start on all
                      three, how an agent or a team is run only where one is (`offeredOn`). */}
                  <MarketSwitch
                    market={data().market}
                    hrefFor={(next) =>
                      withFilter(
                        tagHref(data().tag, sort(), FIRST_PAGES, next),
                        offeredOn(next, data().filter),
                      )
                    }
                  />
                </div>
                {/* The sell-side door on the surface it buys. It carries the tag, like the home
                  widget and `/tags`' "Start a new tag" do: a door that drops what the visitor was
                  looking at makes them retype the one fact this page already knows. Where it goes
                  is `~/claim-door`'s answer: `/claim` where a checkout rail is installed, the
                  dashboard's rank panel where there is none. */}
                <p class="tag-cta">
                  <a href={cta()} data-claim-cta>
                    Claim your rank on this board
                  </a>
                </p>
                {/*
                D56's orderings — plain links, one URL per view, no script. One control for every
                board: a reader comparing Humans, Agents and Teams compares them on the same
                column.
              */}
                <nav class="market-switch" aria-label="Choose an ordering">
                  <For each={["paid", "hours", "earned"] as const}>
                    {(option) => (
                      <a
                        class="market"
                        aria-current={sort() === option ? "page" : undefined}
                        href={withFilter(href(data().tag, option), data().filter)}
                      >
                        {SORT_LABEL[option]}
                      </a>
                    )}
                  </For>
                </nav>
                {/*
                What the ordering does NOT change. The `#` is the rank the seller paid for on
                every view, so an hours-sorted board can legitimately open with "#7" — and a
                reader who has not been told that reads it as a broken list rather than as the
                rule.
              */}
                <Show when={sort() !== "paid"}>
                  <p class="board-basis fineprint">
                    Sorted by {SORT_LABEL[sort()].toLowerCase()}. The # is still the rank each
                    seller paid for today.
                  </p>
                </Show>
                {/* Spec 036: the filters this board reads, as a form that needs no script. Its
                    address is this board's own canonical URL, so tag, market, ordering and pages
                    ride along and only the filter changes. */}
                <FilterBar
                  base={tagHref(data().tag, sort(), pages(), data().market)}
                  market={data().market}
                  filter={data().filter}
                  typedHost={asked().typed.operated_by}
                  filtered={asked().present}
                />
              </header>

              {/*
              Three markets, never mixed (D54, D118) — Humans, software and a team selling as one
              unit are different purchases, and on one list a seller serving twenty buyers at once
              outranks twenty people working around the clock by arithmetic rather than merit. ONE
              of them per page, Humans unless the URL names another, with the switch beside the
              title.
            */}
              <MarketBoard
                tag={data().tag}
                market={data().market}
                board={data().board}
                sort={sort()}
                pages={pages()}
                held={data().held}
                claimHref={cta()}
                now={now()}
                filter={data().filter}
                refusal={data().refusal}
              />

              {/*
              Paid ranking is disclosed ON THE BOARD, not only in the Terms (D48): a board that
              looks editorial while being paid placement is exactly what ranking-transparency rules
              exist to catch. Fine print directly under the board it describes,
              beside the legend over it, and never only in a tooltip.
            */}
              <p class="board-basis fineprint">
                Ranked by what sellers paid to appear here today. Time sold and earnings are shown
                beside every seller, so you can judge for yourself.
              </p>

              {/*
              The live patcher: a plain file, no framework, loaded per route rather than from the
              shell — which route is live is a property of the route (D64 says every route is, but
              each declares its own topics). `defer` so it never competes with first paint.
            */}
              <script src="/live.js" defer />
            </>
          );
        }}
      </Show>
    </main>
  );
}

// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition, useLocation } from "@solidjs/router";
import { For, type JSX, Show } from "solid-js";

// The Humans / Agents / Teams switch every board page wears, from its own module: importing the
// board row module for it would inline the whole row sheet into this page for three links.
import { MarketSwitch } from "~/board/market-switch";
// The counted noun that agrees with its number, shared with the boards. This page counts
// something in five separate sentences and the market has one tag on it today, so every one of
// them was rendering the singular case as "1 tags". `timeSold` is the rows' own format.
import {
  countOf,
  MARKET_LABEL,
  type Market,
  marketFrom,
  marketParam,
  tagBoardHref,
  timeSold,
} from "~/board-format";
import type { TagRow } from "~/server/tags";

import "./tags.css";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

/**
 * The tag index at `/tags`: every tag with ranks claimed today, in ONE market (Humans
 * by default, `?market=agents` for the agents and `?market=teams` for the teams, the same
 * switch every board page wears).
 *
 * This is the discovery hub — the page that answers "what is being fought over on Ever Now right
 * now" — and it holds the same three properties as the boards it links to:
 *
 *  1. Server-rendered complete. Every row, the counts and the filter's result are in the initial
 *     HTML; a crawler or an agent reading the raw response sees the whole index.
 *  2. The ordering is disclosed. Busiest means money, not claim count — the same paid basis every
 *     board runs on (D48), said in plain text where the ordering is visible.
 *  3. The filter is a plain GET form. The server filters from the query param and renders the
 *     result as ordinary HTML, so searching works with JavaScript disabled, in a text browser,
 *     and for an agent that only speaks HTTP.
 *
 * # One market's numbers, so they match the boards they link to
 *
 * Every figure on the page is the shown market's: a tag's ranks claimed, ranks paid, time sold and
 * earned today on its Humans (or Agents, or Teams) boards. Counting every market had this page say
 * 3 for plumbing while `/tag/plumbing` said 2, and every tag link carries the
 * market, so the click lands on the board the number counted.
 *
 * # Two blocks over one population
 *
 * The busiest list is a RANKING and is therefore money-ordered. The A–Z grid below it is an
 * INDEX and is therefore alphabetical, and it is the block that makes this page's name true: with
 * only the busiest list, "every market on Ever Now" was a claim about a hundred of them. Both read the
 * same set — tags with at least one claim today, which is exactly the set whose boards are not
 * 404s — so the grid can never link somewhere the index says exists and the board denies.
 */

/**
 * How many tags the busiest list requests. The API caps its own answer at 500; this is the page's
 * budget, not the API's.
 *
 * 100, down from 200: the measurement matrix priced the difference — 200 rows put mobile
 * main-thread work and FCP under the performance gate (94 < 98). The rows-per-page budget
 * exists for exactly this page shape.
 */
const LIMIT = 100;

/**
 * How many chips one A–Z page carries.
 *
 * Deliberately the same number as the list above it, and deliberately well under the page
 * budget's allowance (it budgets the grid at up to 500 rendered in full, chunked beyond that — and at the
 * measured corpus, 2,032 tags carry a claim on an ordinary day, so this page is already past the
 * point where "in full" was ever going to be the answer).
 *
 * A chip is a name and a count. A busiest row is a name, a count, an amount, two `title`
 * attributes and a visually-hidden phrase — so a hundred chips cost materially less than the
 * hundred rows this page already carries at 100/100. That was the argument for the number, and it
 * asked the next measurement to price it: *"`/tags` is in the matrix, the next run prices it
 * against the ≥98 gate, and if it moves, THIS constant is the dial."*
 *
 * # It moved, so the dial turned
 *
 * Measured on the 2,000-tag corpus: at 100 chips, mobile scored **95** with LCP 1800ms and TBT
 * 212ms, against 100 / 1042ms / 4ms before the grid existed. The reasoning above was sound about
 * the cost PER chip and wrong about the total — this page is runtime-free, so all of that is style
 * and layout, and doubling an already hundred-item page is what the budget could not absorb.
 *
 * `content-visibility: auto` was tried first and is recorded in `app.css` as the wrong answer: it
 * restored performance to 100 and dropped ACCESSIBILITY to 96, because a skipped subtree has no
 * layout and `target-size` then correctly reports a hundred zero-size tap targets.
 *
 * Fifty is half the layout at no cost to the index's completeness — the grid is cursor-paginated,
 * so every tag is still reachable, in twice as many pages. If a future run still misses the gate,
 * the next dial is the chip's own structure (it is a flex container with two children; it does not
 * have to be) rather than this number again.
 */
const GRID = 50;

/**
 * A tag row with the per-market figures the index gains: the time sold and the
 * counted earnings on the tag's boards in the shown market today. Optional, so the page renders
 * against an API that does not send them yet: a row without them reads "—", the board rows'
 * empty-cell mark, exactly as a seller with nothing sold does.
 */
type MarketTagRow = TagRow & {
  readonly seconds_sold?: number | undefined;
  readonly earned_minor?: number | undefined;
};

/**
 * The index's loader. Exported for `board-cache-key.ssr.test.tsx`, which holds its cache key
 * (`loadTags.keyFor`, spec 016 FR-061) injective over the views a URL can name.
 */
export const loadTags = query(async (q: string, from: string, market: Market) => {
  "use server";
  // Dynamic import so the server module (and its process.env) never reaches a client bundle —
  // same pattern as the board and market routes.
  const { filterTags, money, tagIndex, tagPage } = await import("~/server/tags");
  const index = await tagIndex(LIMIT, market);
  const rows = filterTags(index.tags, q) as readonly MarketTagRow[];
  // Whitespace is not a query — the same rule `filterTags` applies, decided ONCE here so the
  // heading, the empty state and the grid below cannot disagree about whether a filter is on.
  const filtering = q.trim() !== "";
  // The grid is not fetched while a filter is on: the page is showing search results, and a
  // browse grid under them answers a question nobody asked, at the cost of a second query.
  const grid = filtering ? null : await tagPage(from, GRID, market);
  return {
    /** Tags with a rank claimed today in this market — the population, from the API. */
    total: index.total,
    /** What the filter actually searched: the busiest fetch, which is smaller than the whole. */
    scanned: index.tags.length,
    q,
    from,
    filtering,
    // Money and time are formatted HERE, on the server, and cross to the page as display text:
    // the page never holds minor units it could be tempted to do arithmetic on, and never
    // computes a fee.
    rows: rows.map(
      (row): TagListRow => ({
        tag: row.tag,
        claims: row.claims_today,
        paid: money(row.paid_today_minor),
        sold: timeSold(row.seconds_sold ?? 0),
        earned: (row.earned_minor ?? 0) > 0 ? money(row.earned_minor ?? 0) : "—",
        // What the biggest holder on this tag is standing on today — the seller framing's price
        // column, and deliberately not the `paid` above it: one is what everybody together
        // spent, the other is the one seller who would have to be beaten. `/tags` never renders
        // it; it rides on this loader rather than a second one so the two framings cannot come
        // to disagree about a tag, which is the whole reason they share a loader at all.
        top: money(row.top_today_minor),
      }),
    ),
    grid: grid && {
      next: grid.next,
      // The grid quotes the total from its OWN read, not the busiest fetch's. The two are the same
      // number, but they are two snapshots of a population that grows all day, and a caption that
      // counts a different moment than the rows beneath it is a caption that will eventually be
      // wrong by one on a busy afternoon.
      total: grid.total,
      // Name and count only (the tag chip): the money column is the RANKING's disclosure, and
      // repeating it beside an alphabetical name would imply an order the grid does not have.
      // The count is this market's ranks claimed, the number `/tag/{tag}` shows for the same
      // market (the index once said 3 for plumbing while /tag/plumbing said 2).
      rows: grid.rows.map((row) => ({ tag: row.tag, claims: row.claims_today })),
    },
  };
}, "tags");

/**
 * A query-string value, or `""`.
 *
 * Same stance as the board's `?market=`: `/tags` is a public URL that gets shared and mangled,
 * and a malformed param must degrade to the unfiltered first page, never to an error. An array
 * (`?q=a&q=b`) arrives as an array and is not a string, so it is no filter and no cursor.
 */
function paramOf(value: string | string[] | undefined): string {
  return typeof value === "string" ? value : "";
}

/**
 * This index's URL (`base` is `/tags` or `/sell/tags`) for a market, a filter and an A–Z cursor,
 * every default left out: the bare URL is the canonical, and a query-string synonym of it would
 * split it in two. `hash` is a fragment to land on, `#all-tags` for the A–Z block.
 */
export function tagsHref(
  base: string,
  view: { market: Market; q?: string; from?: string },
  hash = "",
): string {
  const params = new URLSearchParams();
  const named = marketParam(view.market);
  if (named) params.set("market", named);
  if (view.q) params.set("q", view.q);
  if (view.from) params.set("from", view.from);
  const tail = params.toString();
  return `${base}${tail ? `?${tail}` : ""}${hash}`;
}

/**
 * The index a URL shows, as `loadTags`' arguments — filter, A–Z cursor and market, the coordinates
 * of its cache entry. The preload reads them here, and so does the cache-key test.
 */
export function tagsArgs(
  query_: Record<string, string | string[] | undefined>,
): [string, string, Market] {
  return [paramOf(query_.q), paramOf(query_.from), marketFrom(paramOf(query_.market))];
}

export const route = {
  preload: ({ location }) => loadTags(...tagsArgs(location.query)),
} satisfies RouteDefinition;

/** One row of the busiest list, as the loader hands it to a seller slot. */
export type TagListRow = {
  readonly tag: string;
  /** Ranks claimed on the tag's boards in the shown market today. */
  readonly claims: number;
  /** Display text, formatted on the server — never a number this page could do arithmetic on. */
  readonly paid: string;
  /** Display text: the time sold on the tag's boards in the shown market today. */
  readonly sold: string;
  /** Display text: the counted earnings on the tag's boards in the shown market today. */
  readonly earned: string;
  /** Display text: the biggest standing on any of this tag's boards today. */
  readonly top: string;
};

/**
 * What the seller framing hands in, and why it is passed rather than branched on here.
 *
 * `/tags` and `/sell/tags` are one component because their ROWS are one thing: the same loader,
 * the same ordering, the same money, so the two pages can never quote a tag differently. Their
 * seller-only blocks are not one thing, and writing them here as a fifth, sixth and seventh
 * `Show when={props.seller}` would bury the seller's page inside the file everybody opens to
 * read the buyer's.
 *
 * So the shared parts stay here and the seller's parts arrive as slots that
 * `routes/sell/tags.tsx` owns. The buyer passes none of them, and that is also the byte
 * guarantee: every slot below renders inside a `Show`, so `/tags` emits none of their markup.
 */
export type SellerSlots = {
  /**
   * Directly under the heading, above everything else — the mint door and the seller's own
   * standings. A seller lands ON the door rather than two hundred rows away from it;
   * the buyer's page has no door to land on.
   */
  readonly lead?: JSX.Element;
  /**
   * The column header row, replacing the buyer's whole. Passed together with `cell` and never
   * without it: a header and its cells are one grid, and two props that must agree are easier to
   * keep agreeing than two branches that can quietly stop.
   */
  readonly head?: JSX.Element;
  /**
   * The extra cells on every busiest row, given that row's figures and the market the index shows
   * — so a door in the row opens a claim on the board the row counted.
   */
  readonly cell?: (row: TagListRow, market: Market) => JSX.Element;
  /** After the A–Z grid: how tags and ranks work, for the audience that pays for them. */
  readonly guide?: JSX.Element;
};

/**
 * A row's four figures as a screen reader hears them, each with its unit: the list is a list to it,
 * not a table, and bare numbers would say nothing.
 *
 * One phrase, not a hidden unit beside each figure. A hidden element is a box of its own with its
 * own line to lay out: with four fewer on each of a hundred rows, the browser builds this page's
 * content in a third less time. `one-item-copy.ssr.test.tsx` holds the count at one per row.
 */
export function figuresSaid(row: TagListRow): string {
  const claims = `${row.claims.toLocaleString("en-US")} ${row.claims === 1 ? "rank" : "ranks"} claimed`;
  return `${claims}, ${row.paid} paid for rank, ${row.sold} time sold, ${row.earned} earned`;
}

/**
 * The busiest list's column labels, shared with the seller's header so the two framings name the
 * same figures the same way: "Ranks claimed", never a bare "Claims", which a reader takes for a
 * refund.
 */
export function TagFigureCols() {
  return (
    <>
      <span class="right tag-col-claims">Ranks claimed</span>
      <span class="right tag-col-paid">Ranks paid</span>
      <span class="right tag-col-sold">Time sold</span>
      <span class="right tag-col-earned">Earned</span>
    </>
  );
}

/**
 * The index, in two framings (Feature 025): the buyer's at `/tags` and the seller's at `/sell/tags`,
 * one component and one loader. Only the seller's carries "Start a new tag" — a buyer is never
 * offered a door that costs money to walk through.
 *
 * # Separate URLs, and the difference has to be real
 *
 * They stay two URLs and each is its own canonical — which is a promise
 * about the CONTENT, not a tag in the head. So the seller framing changes the title, the
 * description, the heading, the disclosure sentence, the columns and the ORDER of the page, and
 * adds the three blocks in {@link SellerSlots}. It takes nothing away: every element the buyer's
 * page has is still on the seller's.
 */
export function TagsIndex(props: { seller?: boolean } & SellerSlots) {
  const location = useLocation();
  const base = () => (props.seller ? "/sell/tags" : "/tags");
  const q = () => paramOf(location.query.q);
  const from = () => paramOf(location.query.from);
  // ONE market, Humans by default; the switch beside the title names the others.
  // `?market=agents` (or `agent`) is the agent index, `?market=teams` the team one.
  const market = () => marketFrom(paramOf(location.query.market));
  // `deferStream` for the same two crawler reasons as the board: rows in the real body, title
  // resolved before `</head>` is flushed.
  const data = createAsync(() => loadTags(q(), from(), market()), { deferStream: true });
  /** This page's URL with its market, filter and cursor, any of them changed. */
  const here = (change: { market?: Market; q?: string; from?: string }, hash = "") =>
    tagsHref(base(), { market: market(), q: q(), from: from(), ...change }, hash);

  /**
   * The canonical, as ONE element with a computed href rather than one per state.
   *
   * `canonical.spec.ts` records why: `@solidjs/meta` accumulates tags rather than replacing them,
   * so two conditional `<Link rel="canonical">` arms can both survive a render and ship a page
   * with two canonicals. A filtered view canonicalises to the index — it is a lens on the page,
   * not a page — while an A–Z page is genuinely different content and names itself, or a crawler
   * is told that twenty pages of the tag index do not exist. The market variants canonicalise onto
   * the same URLs, the stance every board page takes.
   */
  const canonical = () =>
    from() === "" ? siteUrl(base()) : siteUrl(`${base()}?from=${encodeURIComponent(from())}`);

  /**
   * The two framings' own words, written side by side so a change to one is read next to the
   * other: these are the two URLs' `<title>` and description, what a search result for each page
   * is made of, and identical ones on two self-canonical URLs are precisely the duplicate each
   * canonical asserts does not exist.
   */
  const heading = () =>
    from() === ""
      ? props.seller
        ? "Tags for sellers · Ever Now"
        : "Tags · Ever Now"
      : props.seller
        ? `Tags A–Z for sellers, after “${from()}” · Ever Now`
        : `Tags A–Z, after “${from()}” · Ever Now`;
  const description = () =>
    props.seller
      ? "Every tag with ranks claimed today, priced for a seller: what the top paid rank on each tag stands on, where you rank, and a door to claim any tag or start a new one."
      : "Every tag with ranks claimed today: the busiest markets first, then the whole index A–Z. Find a market or start a new one on Ever Now.";

  return (
    <main class={props.seller ? "tags-page seller-tags" : "tags-page"}>
      <Title>{heading()}</Title>
      <Unfurl />
      <Meta name="description" content={description()} />
      <Link rel="canonical" href={canonical()} />

      <Show when={data()}>
        {(index) => (
          <>
            <header class="tags-head">
              <div class="board-headline">
                <h1>{props.seller ? "Tags for sellers" : "Tags"}</h1>
                {/* The cursor and the filter survive a market switch: a tag name is a cursor in
                    either market's A–Z, and a filter is a question about names. */}
                <MarketSwitch market={market()} hrefFor={(next) => here({ market: next })} />
              </div>
              <p class="tags-sub">
                {/* The filtered view names both numbers — "N of M" — because a filter that
                    silently hides the whole is how a busy index gets mistaken for a quiet one.
                    M is what the filter SEARCHED, which is the busiest fetch and not necessarily
                    the population; when those differ the line below says so in as many words,
                    rather than this one saying "the busiest 3" about a market that has three. */}
                <Show
                  when={index().filtering}
                  fallback={
                    <>
                      {countOf(index().total, "tag")} with {MARKET_LABEL[market()]} ranks claimed
                      today
                    </>
                  }
                >
                  {/* "N of M tags match" reads as a slice of something bigger, which is a
                      strange thing to say when every one of them matched. The all-matched case
                      says so instead, and both agree with their number. */}
                  <Show
                    when={index().rows.length > 0 && index().rows.length === index().scanned}
                    fallback={
                      <>
                        {index().rows.length.toLocaleString("en-US")} of{" "}
                        {countOf(index().scanned, "tag")} match “{index().q}”
                      </>
                    }
                  >
                    All {countOf(index().rows.length, "tag")} match “{index().q}”
                  </Show>
                </Show>
              </p>
              {/*
                The seller's page leads with its door. Everything below this
                point is between a seller and the one control they came here to use, and on a
                phone that is most of a minute of scrolling. `/tags` passes no lead and renders
                nothing here.
              */}
              <Show when={props.lead}>{(lead) => lead()}</Show>

              {/*
                A plain GET form: the server filters from `?q=` and renders the result, so this
                works with no JavaScript at all — which is the entire reason it is not a live
                type-ahead. The input echoes the current filter because the filtered page is a
                real URL someone will share, and the market rides along as a hidden field so a
                filter on the agent index stays on it.
              */}
              <form class="tag-filter" method="get" action={base()}>
                <label for="tag-q">Filter</label>
                <input
                  id="tag-q"
                  name="q"
                  type="text"
                  value={q()}
                  placeholder="e.g. rust, tax, portrait"
                  autocomplete="off"
                />
                <Show when={marketParam(market())}>
                  {(named) => <input type="hidden" name="market" value={named()} />}
                </Show>
                <button type="submit">Filter</button>
                <Show when={index().filtering}>
                  <a class="tag-filter-clear" href={here({ q: "", from: "" })}>
                    Clear
                  </a>
                </Show>
              </form>
            </header>

            <Show
              when={index().rows.length > 0}
              fallback={
                <p class="tags-empty">
                  <Show when={index().filtering} fallback={<>No tags yet today.</>}>
                    No tags match “{index().q}”.
                  </Show>{" "}
                  <Show
                    when={props.seller}
                    fallback={
                      <>
                        Any tag can be started <a href="/sell#new-tag">by a seller</a>.
                      </>
                    }
                  >
                    {/* It points with a link rather than a direction because a filtered page can
                        be scrolled anywhere, and the mint block leads the page. */}
                    Any tag can be started: <a href="#new-tag">start one</a>.
                  </Show>
                </p>
              }
            >
              {/* Named columns, like the boards: a figure with no label on it is decoration. The
                  seller framing replaces the whole row rather than appending to it, because its
                  grid has different tracks and a header assembled from two places is a header
                  that drifts out of line with its cells on the first change to either. */}
              <Show
                when={props.head}
                fallback={
                  <div class="tag-cols">
                    <span class="tag-col-tag">Tag</span>
                    <TagFigureCols />
                  </div>
                }
              >
                {(head) => head()}
              </Show>
              {/* An ordered list because the order carries meaning — it is a ranking of markets
                  by money, and a screen reader should hear it as one. */}
              <ol class="tag-list">
                <For each={index().rows}>
                  {(row) => (
                    <li class="tag-row">
                      {/*
                        The visually-hidden suffix exists because tag names are DATA: a tag
                        literally named "go" reads as generic link text to an auditor (and one
                        day a tag will be named "here"). Real text rather than an aria-label,
                        because auditors and translators read text content — an aria-label was
                        tried first and Lighthouse's link-text check does not consult it.
                      */}
                      <a class="tag-name" href={tagBoardHref(row.tag, market())}>
                        {row.tag}
                        {/* On a phone the seller's page drops the figures' columns, and `.tag-said`
                            lets it drop them here too. The buyer's page shows them everywhere. */}
                        <span class="sr-only">
                          <Show
                            when={props.seller}
                            fallback={`, today's board, ${figuresSaid(row)}`}
                          >
                            , today's board<span class="tag-said">, {figuresSaid(row)}</span>
                          </Show>
                        </span>
                      </a>
                      {/* What the eye reads. The same figures are in `figuresSaid` above with their
                          units, so a screen reader hears each one once. */}
                      <span class="tag-claims" aria-hidden="true">
                        {row.claims.toLocaleString("en-US")}
                      </span>
                      <span class="tag-paid" aria-hidden="true">
                        {row.paid}
                      </span>
                      <span class="tag-sold" aria-hidden="true">
                        {row.sold}
                      </span>
                      <span class="tag-earned" aria-hidden="true">
                        {row.earned}
                      </span>
                      {/* The seller's cells, on the SAME row the buyer reads — the ruling keeps
                          one list rather than two, so a tag can never be described one way here
                          and another way at `/sell/tags`. */}
                      <Show when={props.cell}>{(cell) => cell()(row, market())}</Show>
                    </li>
                  )}
                </For>
              </ol>
            </Show>

            {/*
              What the reader is NOT seeing, stated where they would otherwise assume they were:
              the list is the busiest slice and the filter searches that slice, so when the
              population is bigger the page says which number is which.
            */}
            <Show when={index().scanned < index().total}>
              <p class="tags-scope fineprint">
                <Show
                  when={index().filtering}
                  fallback={
                    <>
                      This list is the busiest {countOf(index().scanned, "tag")}. All{" "}
                      {index().total.toLocaleString("en-US")} are in the{" "}
                      <a href={here({}, "#all-tags")}>A–Z index</a> below.
                    </>
                  }
                >
                  The filter searches the busiest {countOf(index().scanned, "tag")}, not all{" "}
                  {index().total.toLocaleString("en-US")}.{" "}
                  <a href={here({ q: "", from: "" }, "#all-tags")}>
                    Clear it to browse every tag A–Z.
                  </a>
                </Show>
              </p>
            </Show>

            {/*
              The ordering disclosure (D48): the busiest list IS a paid order (the API sorts by
              money), so the page says so, as fine print under the list it describes
              (disclosures stay, small and muted). Both framings disclose; a buyer is
              told what the ordering is, and a seller what it costs them.
            */}
            <Show
              when={props.seller}
              fallback={
                <p class="board-basis fineprint">
                  Ordered by what sellers paid to rank on each tag today, the paid basis every board
                  on Ever Now discloses.
                </p>
              }
            >
              <p class="board-basis fineprint">
                This order is bought: tags rank by what sellers paid onto them today, and so do the
                sellers inside each one. A rank claim is live once paid, is not refunded, and is not
                a bid. <a href="#how-ranking-works">How it works</a>.
              </p>
            </Show>

            {/*
              The other door. This page's filter narrows the tags ALREADY on it; somebody looking
              for a person, or for a tag with no ranks today, needs the lookup instead.
            */}
            <p class="tags-search fineprint" data-tags-search>
              Looking for a seller or a tag by name? <a href="/search">Search for it</a>.
            </p>

            {/*
              The A–Z index. Present only when the page is browsing rather
              than searching, which is also why the filter form above does not carry the cursor:
              submitting a filter starts a new question at the top of the index, and a `from` that
              survived into a filtered URL would silently scope a search to one alphabetical page.
            */}
            <Show when={index().grid}>
              {(grid) => (
                <section class="tag-grid-block" id="all-tags">
                  <h2>All tags, A–Z</h2>
                  <p class="tags-sub">
                    {/* Which slice of the whole this is, in the two numbers that answer it, and
                        what the number on each chip is. The crawl guarantee for tag boards is
                        /sitemap-tags.xml, not a walk through these pages; this block is the
                        path a person takes. */}
                    {/*
                      Three sentences, not one with two numbers in it. "The first 1 of 1 tags"
                      is what the single-number version says on today's market — a caption that
                      announces a slice where there is no slice, and gets the plural wrong on the
                      way. The first page says "the first N of M" only when there IS an M beyond
                      the N; when the page holds the whole index it says so.
                    */}
                    <Show
                      when={index().from !== ""}
                      fallback={
                        <Show
                          when={grid().rows.length < grid().total}
                          fallback={
                            <>Every tag, in name order: {countOf(grid().total, "tag")} so far.</>
                          }
                        >
                          The first {grid().rows.length.toLocaleString("en-US")} of{" "}
                          {countOf(grid().total, "tag")}, in name order.
                        </Show>
                      }
                    >
                      {grid().rows.length.toLocaleString("en-US")} of {countOf(grid().total, "tag")}
                      , in name order, continuing after “{index().from}”.
                    </Show>{" "}
                    {/* What the count on a chip IS: the shown market's ranks
                        claimed today, the number the tag's own board shows for that market. */}
                    <span class="tags-key">
                      Numbers: ranks claimed today on each tag's {MARKET_LABEL[market()]} board.
                    </span>
                  </p>
                  <Show
                    when={grid().rows.length > 0}
                    fallback={
                      <p class="tags-empty">
                        {/*
                          Two different emptinesses, and only one of them is about a cursor.
                          Observed on now.ever.co: a first visit to /tags — no `from`,
                          no tags in existence — told the reader "this cursor is past the end of
                          the index" and offered "Start from the top", which is the page they were
                          already on. A reader who has paged nowhere has no cursor to be past the
                          end of, so the branch is the same `index().from` the caption reads, and
                          the two sentences can no longer disagree about which page this is.
                        */}
                        <Show
                          when={index().from !== ""}
                          fallback={
                            <>
                              No tag has been started yet. A tag exists once a seller claims rank on
                              it, and{" "}
                              <Show
                                when={props.seller}
                                fallback={<a href="/sell#new-tag">any word can be one</a>}
                              >
                                <a href="#new-tag">you can start one</a>
                              </Show>
                              .
                            </>
                          }
                        >
                          Nothing here: this cursor is past the end of the index.{" "}
                          <a href={here({ from: "" }, "#all-tags")}>Start from the top.</a>
                        </Show>
                      </p>
                    }
                  >
                    <ul class="tag-grid">
                      <For each={grid().rows}>
                        {(chip) => (
                          <li>
                            <a class="tag-chip" href={tagBoardHref(chip.tag, market())}>
                              <span class="tag-chip-name">{chip.tag}</span>
                              {/* The count is a number beside a name; the unit is said for a
                                  screen reader, which otherwise hears "rust 4". */}
                              <span class="tag-chip-count">
                                {chip.claims.toLocaleString("en-US")}
                                <span class="sr-only">
                                  {" "}
                                  {chip.claims === 1 ? "rank" : "ranks"} claimed today
                                </span>
                              </span>
                            </a>
                          </li>
                        )}
                      </For>
                    </ul>
                  </Show>
                  {/*
                    Forward and back-to-the-top, and no "Previous".
                    The cursor is a tag name, so walking forward is one comparison; walking back
                    needs its own descending query and a second cursor, and a "Previous" that
                    silently meant "the top" would be the kind of half-true control this page is
                    otherwise careful to avoid. Both links are real URLs — the pager works with no
                    JavaScript, like everything else here.
                  */}
                  <nav class="tag-pager" aria-label="A–Z pages">
                    <Show when={index().from !== ""}>
                      <a href={here({ from: "" }, "#all-tags")}>First page</a>
                    </Show>
                    <Show when={grid().next}>
                      {(next) => (
                        <a class="tag-pager-next" href={here({ from: next() }, "#all-tags")}>
                          Next, after “{next()}”
                        </a>
                      )}
                    </Show>
                  </nav>
                </section>
              )}
            </Show>
          </>
        )}
      </Show>

      {/*
        The seller's explainer, last: a reader who scrolled the whole index is the one asking how
        any of it works. A slot, because it lives in `routes/sell/tags.tsx` with the rest of the
        seller's page.
      */}
      <Show when={props.guide}>{(guide) => guide()}</Show>
    </main>
  );
}

/** `/tags`: the buyer's index. */
export default function TagsPage() {
  return <TagsIndex />;
}

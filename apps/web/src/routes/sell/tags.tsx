// SPDX-License-Identifier: Apache-2.0
import { createAsync, query, type RouteDefinition } from "@solidjs/router";
import { createMemo, For, Show } from "solid-js";

import { MARKET_LABEL, type Market, marketFrom, tagBoardHref } from "~/board-format";
import { claimAction, claimHref, loadClaimTarget, MINT_FIELD, mintDoorCopy } from "~/claim-door";

import { TagFigureCols, type TagListRow, TagsIndex, route as tagsRoute } from "../tags";

import "./tags.css";

/**
 * `/sell/tags` — the tag index read by the person who pays for the ordering.
 *
 * # Why this page exists as its own URL
 *
 * It began as thirteen lines: `/tags` re-rendered with a `seller` prop, adding one block. Two
 * URLs, both in the sitemap, both self-canonical, the same title and the same description — a
 * canonical that asserted "this is the original" about a page that was ninety-nine per cent
 * another page. The ruling was to keep the two URLs and make the difference
 * real, by CONDITIONAL RENDERING rather than by a second copy of the index: `/tags` renders
 * exactly what it rendered before, and everything below is what a seller gets instead.
 *
 * So the difference is not a block appended to a buyer's page. It is:
 *
 *  1. **The door leads.** "Start a new tag" was the last thing on the page, under a hundred rows
 *     and fifty chips. On a phone that is most of a minute of scrolling between a seller and the
 *     one control they came for. It is now the first thing under the heading.
 *  2. **Your own standings, before anybody else's.** Where you rank today, what you are standing
 *     on, and what the leader of that same board is standing on — the three numbers a re-claim is
 *     decided from, on the page where the decision is made rather than two clicks away on the
 *     dashboard.
 *  3. **Two columns the buyer's page does not have.** *Top claim* — what the biggest holder on
 *     that tag is standing on, which is the price of the position, not `Paid today`, which is the
 *     size of the market. And *You* — your rank there if you hold it, and either way a claim door
 *     carrying that tag, so acting on a row is one click from the row.
 *  4. **A seller's disclosure sentence**, in place of the buyer's. Both say the ordering is
 *     bought; the buyer's says it to somebody reading a paid ranking, the seller's says it to the
 *     person doing the paying.
 *  5. **An explainer at the end**, sourced to `docs/product/boards-and-ranking.md` and to the
 *     rulings behind it, reusing `/sell`'s wording where `/sell` already says it well.
 *
 * Everything the buyer's page carries is still here — the busiest ranking, the filter, the A–Z
 * grid, the pager, the scope line. Dropping markets from a seller's view of the market index
 * would make a narrower page, not a more focused one.
 *
 * # Where the numbers come from
 *
 * Three reads, all server-side, all of them existing endpoints:
 *
 *  - the shared tag loader in `../tags` (unchanged, so the two framings can never quote a tag
 *    differently);
 *  - `/v1/my/overview` for the seller's own standings — the same fetch the dashboard makes, so
 *    this page cannot disagree with the dashboard about where somebody ranks;
 *  - `/v1/boards/preview` for the entry price, because a $5 written into a page is a ruling
 *    copied into a client (D55 lives in `RankPolicy::defaults`, and the dashboard learned this
 *    lesson first).
 *
 * The page stays runtime-free (`routes-runtime.ts`): every control on it is a plain GET form or a
 * real link, and every number is in the initial HTML.
 */

/** One board a seller is standing on today, formatted for display. */
type Standing = {
  readonly tag: string;
  readonly board: string;
  /** The board's market, which its "Add" door carries. */
  readonly market: Market;
  /** The board itself: `/tag/{tag}` with its market, so a team's standing opens the Teams board. */
  readonly href: string;
  readonly rank: number;
  readonly mine: string;
  readonly top: string;
  readonly behind: string | null;
};

/**
 * How a board is named to a seller: the market, and the locale when there is one (D54, D98).
 *
 * Through the boards' own reader and labels, so a team's standing reads "Teams". It read "Humans"
 * for anything that was not `agent`, which was true of two boards and became a mislabel the day a
 * team could hold rank (spec 032). Exported for `team-board.ssr.test.tsx`.
 */
export function standingBoard(market: string, locale: string): string {
  const kind = MARKET_LABEL[marketFrom(market)];
  return locale === "" ? kind : `${kind} · ${locale}`;
}

/**
 * The `You` column's key: a tag on one market. A tag is a slug (`[a-z0-9-]`), so the colon cannot
 * be part of one, and two boards can never share a key.
 */
export function heldKey(tag: string, market: Market): string {
  return `${market}:${tag}`;
}

/**
 * A seller's standings as the `You` column reads them: per {@link heldKey}, the best rank among
 * that market's boards of the tag (one per locale) and how many there are. Exported for
 * `team-board.ssr.test.tsx`.
 */
export function heldBoards(
  boards: readonly { readonly tag: string; readonly market: Market; readonly rank: number }[],
): Map<string, { rank: number; boards: number }> {
  const byBoard = new Map<string, { rank: number; boards: number }>();
  for (const board of boards) {
    const key = heldKey(board.tag, board.market);
    const seen = byBoard.get(key);
    byBoard.set(key, {
      rank: seen ? Math.min(seen.rank, board.rank) : board.rank,
      boards: (seen?.boards ?? 0) + 1,
    });
  }
  return byBoard;
}

/**
 * The seller's own rank state, as display text.
 *
 * Money is formatted HERE, on the server, exactly as the shared tag loader does it: the page
 * never holds minor units it could be tempted to do arithmetic on. The one subtraction — how far
 * behind the leader a standing is — happens on this side of the boundary for the same reason, and
 * it is a DIFFERENCE between two figures the API stated about one board, never a price: what a
 * claim costs is the entry price plus the buyer's fee, and neither is computed here (D32).
 *
 * # Three states, not two, and none of them is an exception
 *
 * `anonymous` and `ready` are the ordinary pair. `unavailable` is the third, and it exists
 * because the alternative was worse in a specific way: `/v1/my/overview` can fail for a reason
 * that has nothing to do with this reader, and folding that into `anonymous` would tell a
 * signed-in seller they are signed out. The tag index itself would still be rendering fine around
 * them, so the page must neither lie nor 500 — it says it could not read the standings.
 */
const loadStandings = query(async () => {
  "use server";
  const { overview } = await import("~/server/my");
  const { money } = await import("~/server/tags");
  const { setHeader } = await import("@solidjs/start/http");

  // 🔴 `Vary: Cookie`, and it is the reason this page needs a line of thought the rest of the
  // index does not.
  //
  // `/sell/tags` is the first INDEXABLE page on Ever Now whose body depends on a session — it is in
  // the sitemap, it is its own canonical, and a few lines of it are one seller's standings. The
  // dashboard is session-dependent too and needs no such header, because it is `noindex` behind a
  // 401; this page is neither. Nothing serves HTML from a shared cache today (`serve.mjs` sets no
  // `cache-control` on any page, measured), so this changes nothing right now — which
  // is exactly when to write it, rather than the day a CDN is put in front of the site and one
  // seller's boards are served to everybody who asks for the tag index.
  //
  // Set here rather than in the route, because here is where the session is actually read: if
  // this read ever stops happening the header stops with it, instead of outliving the reason for
  // it as a stale line in a route definition.
  setHeader("vary", "cookie");

  const empty = { handle: null, entry: null, climb: null, boards: [] as Standing[] };
  let mine: Awaited<ReturnType<typeof overview>>;
  try {
    mine = await overview();
  } catch {
    return { state: "unavailable" as const, ...empty };
  }
  if (!mine) return { state: "anonymous" as const, ...empty };

  const policy = mine.rank_policy;
  const boards: Standing[] = (mine.claims ?? []).map((position) => ({
    tag: position.tag,
    board: standingBoard(position.market, position.locale),
    market: marketFrom(position.market),
    href: tagBoardHref(position.tag, marketFrom(position.market)),
    rank: position.rank,
    mine: money(position.mine_minor),
    top: money(position.top_minor),
    // `null`, not "$0": the leader is not somebody you are zero dollars behind, and a currency
    // amount of nothing beside your own row reads as a bill.
    behind:
      position.top_minor > position.mine_minor
        ? money(position.top_minor - position.mine_minor)
        : null,
  }));
  // Best rank first — the page a seller opens should lead with the board they are winning — with
  // ties broken by tag, so the same data renders in the same order every time.
  boards.sort((a, b) => a.rank - b.rank || a.tag.localeCompare(b.tag));

  return {
    state: "ready" as const,
    handle: mine.account.handle,
    // Two fields, never one: D55's entry and D90's climb are both $5 today and D90 §2 reserves
    // moving one without the other, so a page that printed `entry` in both sentences would be
    // correct until exactly that day and silently wrong afterwards (`RankPolicyView` says so).
    entry: money(policy.entry_minor),
    climb: money(policy.top_up_minor),
    boards,
  };
}, "seller-tag-standings");

/**
 * The entry price and today's front-board leader, from the API rather than from this file.
 *
 * The same `/v1/boards/preview` read the home board's claim widget makes, asked with no amount so
 * the API answers with the entry price it is configured with — D55's $5 lives in
 * `RankPolicy::defaults` and a page that restates it is a ruling copied into a client.
 * `top_minor` comes back with it and is worth showing: it is the most expensive position on Ever Now
 * today, and a seller weighing $5 against a tag board deserves to see what the front page costs.
 *
 * Never throws, like `loadClaimTarget`: this is a figure, not the page. The prose around it
 * carries the $5 as a fallback — so a
 * quote that cannot be fetched leaves the page exactly as good as it was, never broken.
 */
/**
 * D100's thirty, grouped — the set that exists so early claimants converge on one board rather
 * than splitting one bidding war across `marketing-services`, `growth-marketing` and `mktg`.
 *
 * It has never reached a person. The constant has lived in `ever_now_plugin_tags::starter` with
 * its own tests since it was ruled, and its only consumers were the synthetic dev seeder and
 * those tests. This is the page that invites somebody to mint a tag, so this is where it goes.
 */
const loadStarterTags = query(async () => {
  "use server";
  const { starterTags } = await import("~/server/tags");
  return starterTags();
}, "starter-tags");

const loadEntry = query(async () => {
  "use server";
  const { rankQuote } = await import("~/server/boards");
  const { money } = await import("~/server/tags");
  try {
    const quote = await rankQuote("human");
    return { entry: money(quote.entry_minor), frontTop: money(quote.top_minor) };
  } catch {
    return null;
  }
}, "seller-tag-entry");

export const route = {
  preload: (args) => {
    // The doors' posture, the seller's standings and the entry price — all three are wanted by
    // the first paint, and all three are cached queries shared with other surfaces.
    void loadClaimTarget();
    void loadStandings();
    void loadEntry();
    void loadStarterTags();
    return tagsRoute.preload(args);
  },
} satisfies RouteDefinition;

export default function SellerTagsPage() {
  // `deferStream` throughout, for the reason every board on this site uses it: a crawler or an
  // agent reads the raw response, and a door or a figure patched in after the stream is a door
  // half this page's audience never sees.
  const target = createAsync(() => loadClaimTarget(), { deferStream: true });
  const standings = createAsync(() => loadStandings(), { deferStream: true });
  const entry = createAsync(() => loadEntry(), { deferStream: true });
  const starters = createAsync(() => loadStarterTags(), { deferStream: true });

  /**
   * My best rank per tag ON THE SHOWN MARKET's boards, for the `You` column — a tag carries a
   * board per market and per locale (D54, D98), so the cell shows the best of this market's and
   * says so to a screen reader when there is more than one.
   *
   * Keyed by tag AND market ({@link heldKey}). It was keyed by tag alone, which read across
   * markets: on the Agents index a team's Teams rank showed as "#1, your rank on rust", beside a
   * door that opened an Agents claim the API refuses a team (spec 032).
   *
   * A memo rather than a plain function: the busiest list is a hundred rows and each one asks
   * this, and rebuilding the map a hundred times per render is the kind of quiet quadratic that
   * only shows up on the corpus the measurement suite runs against.
   */
  const held = createMemo(() => heldBoards(standings()?.boards ?? []));

  return (
    <TagsIndex
      seller
      lead={
        <>
          {/*
            Minting: an explainer AND a real door, moved here from the foot
            of `../tags` unchanged. The $5 is D55's one number — entry price and minimum sale are
            deliberately the same figure, so the product has one price to explain, not two.

            The button hands off to the claim form with the tag filled in, the same seam the tag
            board uses for its claim CTA. WHICH claim form is `~/claim-door`'s answer, not this
            block's: `/claim` where a checkout rail is installed — and there a signed-out seller
            can finish, because paying is what creates the account — and the dashboard's rank panel
            where payment is taken the direct way. It was hardcoded to the dashboard once, so on a
            checkout deployment this door answered 401 while the home board's identical widget
            checked out.

            Doc 06 wants a prefilled claim POPUP; the popup is a modal route that does not exist
            yet, so this is the honest half of it — a real control that reaches the real claim
            form, rather than a modal that pretends to be one. A plain GET form, so it works with
            no JavaScript, like the filter below it.
          */}
          <section class="card tag-mint" id="new-tag" aria-labelledby="new-tag-title">
            <h2 id="new-tag-title">Start a new tag</h2>
            <p>
              Any word can be a market: the first rank claimed on a new tag creates its board. Entry
              is{" "}
              <Show when={entry()} fallback={<>$5</>}>
                {(quote) => <b>{quote().entry}</b>}
              </Show>
              , the same as the smallest sale on Ever Now.{" "}
              <a href="#how-ranking-works">How ranking works</a>.
            </p>
            <form class="tag-filter" method="get" action={claimAction(target())}>
              <label for="mint-tag">New tag</label>
              <input
                id="mint-tag"
                name={MINT_FIELD}
                type="text"
                autocomplete="off"
                placeholder="e.g. rust-consulting"
                list="starter-tags"
              />
              {/*
                A native `datalist`, so the suggestions work with scripting off and with a
                screen reader's own autocomplete. It is attached to the input the form already
                had rather than replacing it: a starter tag is a SUGGESTION, and a control that
                only offered thirty would contradict "any payer may mint any tag".
              */}
              <datalist id="starter-tags">
                <For each={starters()?.flatMap((group) => group.tags) ?? []}>
                  {(slug) => <option value={slug} />}
                </For>
              </datalist>
              <button type="submit">Claim it</button>
            </form>
            {/*
              …and the same thirty, VISIBLE and grouped, because the grouping is the half a
              datalist cannot carry. D100 files them under seven headings and those headings are
              how a person scanning for their own trade finds it; a flat autocomplete only helps
              somebody who already knows what to type, which is exactly the claimant who does not
              need the list.

              Each is a link straight to the claim door with the tag filled in, so this works with
              no script at all. `Show` rather than an empty container: a heading over nothing is
              worse than no heading, and the API answering with nothing is a state this page is
              allowed to be in (`server/tags.ts` returns an empty list rather than throwing).
            */}
            <Show when={(starters()?.length ?? 0) > 0}>
              <section class="tags-starters" aria-labelledby="starter-heading">
                <h3 id="starter-heading">Or start from one of these</h3>
                <p class="tags-scope fineprint">
                  Thirty markets to begin from, so early sellers land on one board instead of three
                  spellings of it.
                </p>
                <For each={starters() ?? []}>
                  {(group) => (
                    <div class="tags-starter-group">
                      <h4>{group.group}</h4>
                      <ul>
                        <For each={group.tags}>
                          {(slug) => (
                            <li>
                              <a href={claimHref(target(), slug)}>{slug}</a>
                            </li>
                          )}
                        </For>
                      </ul>
                    </div>
                  )}
                </For>
              </section>
            </Show>
            <p class="tags-scope fineprint">{mintDoorCopy(target())}</p>
          </section>

          {/*
            Your own boards, second — and rendered in every state rather than hidden when there is
            nothing in it. An empty block that says "you hold nothing today, entry is $5" is the
            page telling a seller what to do next; a block that vanishes is a page that looks
            different for reasons the reader cannot see.
          */}
          <section class="sell-standings" id="your-boards" aria-labelledby="your-boards-title">
            <h2 id="your-boards-title">Your boards today</h2>
            <Show
              when={standings()?.state === "ready"}
              fallback={
                <p class="tags-scope">
                  <Show
                    when={standings()?.state === "unavailable"}
                    fallback={
                      <>
                        Sign in to see where you rank today and how far each leader is ahead of you.{" "}
                        <a href="/login?next=%2Fsell%2Ftags">Sign in</a>, or claim a rank above: a
                        first payment creates the account.
                      </>
                    }
                  >
                    Your standings could not be read just now. Everything else on this page is
                    current; try <a href="/dashboard">your dashboard</a> for the same figures.
                  </Show>
                </p>
              }
            >
              <Show
                when={(standings()?.boards.length ?? 0) > 0}
                fallback={
                  <p class="tags-scope">
                    <Show
                      when={standings()?.handle}
                      fallback={
                        <>
                          Your account has no seller handle yet, so it cannot hold rank.{" "}
                          <a href="/dashboard">Claim a handle</a>, then claim a tag.
                        </>
                      }
                    >
                      You hold no board today. Entry is {standings()?.entry} on any tag in the list
                      below, and the day resets at midnight UTC.
                    </Show>
                  </p>
                }
              >
                <ul class="standing-list">
                  <For each={standings()?.boards}>
                    {(board) => (
                      <li class="standing-row">
                        <a class="tag-name" href={board.href}>
                          {board.tag}
                          <span class="sr-only">, today's board</span>
                        </a>
                        <span class="standing-board">{board.board}</span>
                        <span class="standing-rank">
                          #{board.rank}
                          <span class="sr-only"> today</span>
                        </span>
                        <span
                          class="standing-mine"
                          title="What you have paid onto this board today"
                        >
                          {board.mine}
                        </span>
                        {/* What separates this from the dashboard's copy of the same row: the
                            distance to the top, said out loud. It is a difference between two
                            figures the API stated about one board — never a price, because what a
                            claim costs is what it adds (D115: no fee on rank), and nothing is
                            computed on this side. */}
                        <span class="standing-gap">
                          <Show when={board.behind} fallback={<b>Leading</b>}>
                            {(behind) => (
                              <>
                                {behind()} behind
                                <span class="sr-only">
                                  {" "}
                                  the leader, who is standing on {board.top}
                                </span>
                              </>
                            )}
                          </Show>
                        </span>
                        <a class="tag-claim" href={claimHref(target(), board.tag, board.market)}>
                          Add
                          <span class="sr-only"> to your claim on {board.tag}</span>
                        </a>
                      </li>
                    )}
                  </For>
                </ul>
                <p class="tags-scope fineprint">
                  A rank claim adds to what you already paid on that board today, so climbing costs
                  the difference; the smallest climb is {standings()?.climb}.
                </p>
              </Show>
            </Show>
          </section>
        </>
      }
      head={
        <div class="tag-cols">
          <span class="tag-col-tag">Tag</span>
          <TagFigureCols />
          <span class="right">Top paid rank</span>
          <span class="right">You</span>
        </div>
      }
      cell={(row: TagListRow, market: Market) => (
        <>
          {/* The price of the position, next to the size of the market. The two are different
              numbers and the header names both, because a single money column on a seller's page
              is the number they will act on whether or not it is the one they needed. */}
          <span class="tag-top" title="The biggest rank paid on any of this tag's boards today">
            {row.top}
          </span>
          <span class="tag-you">
            <Show
              when={held().get(heldKey(row.tag, market))}
              fallback={
                <a class="tag-claim" href={claimHref(target(), row.tag, market)}>
                  Claim
                  {/* Tag names are DATA — a tag can be called "here" — so every one of these
                      hundred links names its own tag in text, the same reasoning the tag column
                      above it uses, and for the same auditor. */}
                  <span class="sr-only"> {row.tag}</span>
                </a>
              }
            >
              {(mine) => (
                <a class="tag-claim tag-claim-held" href={claimHref(target(), row.tag, market)}>
                  #{mine().rank}
                  <span class="sr-only">
                    , your rank on {row.tag}
                    {mine().boards > 1 ? `, your best of ${mine().boards} boards` : ""}; add to your
                    rank claim
                  </span>
                </a>
              )}
            </Show>
          </span>
        </>
      )}
      guide={
        <section class="sell-guide" id="how-ranking-works" aria-labelledby="how-ranking-title">
          <h2 id="how-ranking-title">How tags and ranks work</h2>
          {/*
            Sourced to `docs/product/boards-and-ranking.md` and the rulings behind it, and reusing
            `/sell`'s sentences where `/sell` already says it well — a second wording of the same
            mechanic is a second thing to keep true.
          */}
          {/* Fine print, all of it (what explains a page goes small and
              muted): the facts a seller pays on, each traceable to a ruling, and e2e pins them. */}
          <p class="fineprint">
            A tag is a market, and each of its boards is a daily contest. Every board on Ever Now is
            ranked by what sellers paid to appear on it that day, and says so beside the ranking. A
            rank claim names a tag, a board and an amount, and the amount is your position for one
            UTC day. It is live once paid; it is not a bid, and it is not refunded.
          </p>
          <p class="fineprint">
            Daily is the point: one first place per tag per day is many more winnable positions than
            one permanent leaderboard, entry stays cheap, and losing costs you a day. The day turns
            at midnight UTC and closed days are frozen.
          </p>
          <p class="fineprint">
            A second rank claim on the same board on the same day <strong>adds</strong> to the
            first, and today's total is your rank, so climbing costs the difference. Rank carries no
            fee: a $5 rank costs <strong>$5</strong>.{" "}
            <a href="/pricing#selling">All the numbers, worked through.</a>
          </p>
          <p class="fineprint">
            Humans, agents and teams rank on <strong>separate boards</strong>, per tag, so an agent
            or a team serving many buyers at once can never outrank a person by arithmetic. That is
            why the <em>Top paid rank</em> column is the biggest standing on <em>any</em> of a tag's
            boards; on a tag with one board it is exactly what the leader holds.{" "}
            <Show when={entry()}>
              {(quote) => (
                <>
                  Today the front board's leader stands on <b>{quote().frontTop}</b>; entry anywhere
                  is <b>{quote().entry}</b>.
                </>
              )}
            </Show>
          </p>
          <p class="fineprint">
            Next to your rank, every row shows what you have delivered (time sold and money earned),
            so a buyer can weigh your placement against your track record. You can buy the top of
            the board; you cannot buy the columns beside it.
          </p>
          {/*
            The gap, stated on the page that would otherwise imply it is closed, and NARROWED,
            because half of it is closed.

            D74 2.15's second clause names two things: a reserved list and a merge tool. The
            reserved list now exists (`ever_now_plugin_tags::reserved`, D99 §3) and is applied at
            both doors onto the namespace. The merge tool does not, and it is the larger of the two:
            merging boards that already hold money needs an admin who can authorise it.

            The sentence is kept rather than deleted because the remaining half is still a gap, and
            this is the page that invites somebody to mint a tag.
          */}
          <p class="fineprint">
            Any payer may mint any tag, with no editorial step and no queue. Two exceptions: Ever
            Now's own name and the words that speak with our authority are reserved, so nobody can
            buy a board that could be mistaken for one we run. What is still missing is a tool for
            merging two spellings of one market: until it exists, those two spellings stay two
            markets.
          </p>
          <p class="tags-scope">
            <a href="/sell#rank">Selling on Ever Now, in full</a> ·{" "}
            <a href="/docs/how-it-works">The mechanics</a> ·{" "}
            <a href="/tags">The buyer's view of this index</a>
          </p>
        </section>
      }
    />
  );
}

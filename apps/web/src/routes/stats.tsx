// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition } from "@solidjs/router";
import { For, Show } from "solid-js";

// The tile table and its three formats live in `counter-strip.ts`, beside `/about`'s strip and
// under vitest. They are not re-derived here on purpose: the live patcher is the SECOND author of
// every string on this page, and two implementations of one format is how a figure changes shape
// the first time it updates.
import { COUNTER_TOPICS, STREAM_CAUSE, statsTiles } from "~/counter-strip";
import type { Stats } from "~/server/stats";
// The figure tile — the big number and its label — shared with `/about`, the dashboard summary
// and this page. It is not in `app.css`, which every response inlines only while
// it fits under the 32 KB ceiling; a component three routes render is not one
// the whole market should carry.
import "./figures.css";
import { siteUrl } from "~/site-origin";

/**
 * `/stats` — radical transparency from day 0.
 *
 * Every figure is computed live from the same database the product runs on; there is no analytics
 * mirror for this page to disagree with. That is the page's entire claim, so three properties are
 * non-negotiable:
 *
 *  1. The numbers are in the server-rendered HTML (`deferStream`, same crawler reasoning as the
 *     board) — a transparency page whose numbers require JavaScript is opaque to exactly the
 *     agents and crawlers Ever Now courts.
 *  2. Zeroes render as zeroes. Day 0 of a marketplace IS mostly zeroes, and hiding them would be
 *     the opposite of the page's premise.
 *  3. **The tiles are LIVE** (D64). A page arguing that its numbers are the
 *     database's cannot be the one page on the site whose numbers stop at first paint — and when
 *     the stream is gone it says so, rather than showing a frozen figure that looks current.
 *
 * ## How it is live, and what it costs
 *
 * Through `counters.js` — the SAME runtime-free patcher `/about` loads — because this grid
 * declares the same DOM contract: `data-live-counters` with the board topics on the list, and one
 * `data-counter`/`data-format`/`data-raw` cell per figure. No third bundle, no new bytes, and
 * `live.js` (the boards' patcher, budget 2048 B gzipped) is untouched by this page: spec 001
 * NFR-1's budget is per VISITOR, and a reader of `/stats` downloads exactly what a reader of
 * `/about` does.
 *
 * The stream is the TRIGGER and the API is the SOURCE. Nothing on the public wire carries a
 * marketplace-wide aggregate — every event is scoped to one seller or one board — so a board frame
 * only means "something changed", and `/v1/stats`, the same endpoint that rendered this grid, says
 * what it changed to. Every figure on the page is one the database produced.
 */

const loadStats = query(async (): Promise<Stats> => {
  "use server";
  const { fetchStats } = await import("~/server/stats");
  return fetchStats();
}, "stats");

export const route = {
  preload: () => loadStats(),
} satisfies RouteDefinition;

export default function StatsPage() {
  const stats = createAsync(() => loadStats(), { deferStream: true });

  return (
    <main class="page-prose">
      <Show when={stats()}>
        {(data) => (
          <>
            <Title>Stats · Ever Now</Title>
            <Meta
              name="description"
              content="Ever Now's live numbers: sellers, slots and hours delivered, buyers, everything paid for time, and today's rank spend. Computed from the database the product runs on, with no analytics mirror in between."
            />
            <Link rel="canonical" href={siteUrl("/stats")} />

            <h1>Ever Now by the numbers</h1>
            {/*
              The methodology line is the page's claim to be believed, so it renders before the
              numbers rather than as a footnote. The liveness note, which says why a tile moves, is
              the fine print under the grid.
            */}
            <p class="stat-methodology">
              Computed live from the same database the product runs on, with no analytics mirror.
              Every figure is one read of the market's own tables, taken when this page was
              requested.
            </p>
            {/*
              The positioned wrapper, and it is load-bearing: the patcher inserts its "showing
              values as of …" note as the grid's PREVIOUS SIBLING, and in normal flow that note
              would shove every tile down. The layout-shift budget is zero, so the note floats
              over the grid — the same fix the boards took (`.board-live > .stale-note`).
            */}
            <div class="stats-live">
              {/*
                The topics ride in the markup, not in the script: the patcher is one shared file
                and must never hold a table of which page subscribes to what. `data-currency`
                declares what these figures were rendered in — the patcher writes dollars and
                nothing else, and would rather label a figure "as of" than relabel it wrongly.
              */}
              <ul
                class="stats-grid"
                data-live-counters=""
                data-live-topics={COUNTER_TOPICS}
                data-currency={data().currency}
              >
                {/*
                  `data-cause` on each tile below says what has to happen in the market for that
                  figure to change — the same table the note under the grid counts from. An agent
                  reading this page can tell a streamed tile from a rendered one without parsing
                  prose, which is the machine half of the disclosure the prose makes to a person.
                */}
                <For each={statsTiles(data())}>
                  {(tile) => (
                    <li class="stat-tile" data-stat={tile.key} data-cause={tile.cause}>
                      {/*
                        Three attributes, three jobs. `data-counter` is the payload key the patcher
                        writes by; `data-format` is how to write it, so the patcher never needs to
                        know what a particular key MEANS; `data-raw` is the integer the API sent,
                        beside the string a person reads — the same construction as a board row's
                        `data-amount`, so nothing parses a formatted number back out of a text node.

                        `data-value` stays: it is what the crawler-facing assertion in
                        `e2e/meta-pages.spec.ts` reads to prove a FIGURE was server-rendered, and it
                        is the one attribute that is deliberately NOT patched — it records what the
                        server sent, which is what that assertion is about.
                      */}
                      <span
                        class="stat-value"
                        data-stat-value
                        data-counter={tile.key}
                        data-format={tile.format}
                        data-raw={tile.raw}
                        data-value={tile.text}
                      >
                        {tile.text}
                      </span>
                      <span class="stat-label">{tile.label}</span>
                    </li>
                  )}
                </For>
              </ul>
            </div>

            {/*
              Below the grid, as fine print (what explains a page goes into
              smaller, lighter type). It is still the second `.stat-methodology`, which is how
              `e2e/stats-live.spec.ts` finds it, and it still says which tiles move.

              "The tiles update in place as the market moves" would be false for five of the
              eight. `counters.js` refreshes on one event, `rank.claimed`; a new listing publishes
              nothing site-wide and a settled sale publishes on `seller/{handle}`, which no
              site-wide surface can subscribe to. So a sale — the market's central act — moves
              nothing here until an unrelated claim lands, and a page that exists to be believed
              would be overstating itself about itself.

              The numbers are never wrong: every refresh re-reads all eight from `/v1/stats`. Only
              a claim that all eight move live would be. So the note is in two halves, both true,
              and the counts come from `STATS_TILES` rather than from a writer's memory —
              `counter-strip.test.ts` fails if the table and this paragraph stop agreeing, which is
              what makes the sentence survive the day a site-wide sale topic lands.
            */}
            <p class="stat-methodology fineprint" data-methodology-liveness>
              Three of the eight tiles update in place: {STREAM_CAUSE} is the only event this site's
              public stream publishes market-wide, and when one lands the whole grid re-reads the
              endpoint that rendered it. A new listing and a settled sale are published to that
              seller's own channel, so the first five tiles show what the server rendered until the
              next claim or the next reload; they are not a live count. If the stream drops, the
              tiles are stamped with the time they were last known good rather than shown as
              current.
            </p>

            <ul class="meta-ctas">
              <li>
                <a href="/today">Today's board</a>
              </li>
              <li>
                <a href="/tags">Browse tags</a>
              </li>
              <li>
                <a href="/about">How Ever Now works</a>
              </li>
            </ul>

            {/*
              `counters.js`, not `live.js`: this page has a figure grid and no board, so it loads
              the counter bundle — the same file `/about` loads, byte for byte. Spec 001 NFR-1's
              2 KB is a budget per VISITOR, and a page that pulled the board patcher to move eight
              numbers would be charging this reader for row-reordering code it can never run.
              `defer` so it never competes with first paint.
            */}
            <script src="/counters.js" defer />
          </>
        )}
      </Show>
    </main>
  );
}

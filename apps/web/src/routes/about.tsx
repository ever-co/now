// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, query, type RouteDefinition } from "@solidjs/router";
import { For, Show } from "solid-js";

import { H2 } from "~/anchors";
import { COUNTER_TOPICS, counterStrip } from "~/counter-strip";
import { PAGE_SECTIONS, sectionsById } from "~/sections";
import type { Stats } from "~/server/stats";
// The figure tile — the big number and its label — shared with `/about`, the dashboard summary
// and this page. It is not in `app.css`, which every response inlines only while
// it fits under the 32 KB ceiling; a component three routes render is not one
// the whole market should carry.
import "./figures.css";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

/**
 * `/about` — the story and the mechanics, in plain words.
 *
 * Every factual claim on this page traces to a ruling; nothing here is marketing-invented:
 *
 *  - Time as the only unit: D31 (docs/product/overview.md).
 *  - Block + floor, buy-now or ascending auction, refunded-in-full bids: D1, D9
 *    (docs/product/auction-mechanics.md).
 *  - The soft-close cap is disclosed on the auction page: D74 2.8.
 *  - Escrow "paid after work", with the exact release question: D40
 *    (docs/product/money-and-fees.md — the question is non-delivery-only by design).
 *  - Daily paid rank boards, always disclosed: D48.
 *  - Fees 5% buyer on top + 10% seller deducted: D32; the worked example follows from it.
 *  - Operating entity: Ever Technologies Ltd is merchant of record at launch: D66.
 *  - Payment infrastructure for time as the horizon: D17 (docs/product/overview.md).
 *
 * The prose is static, and lives in JSX rather than a CMS because the rulings are the source of
 * truth and a second copy would drift.
 *
 * ## Six headings, and one that comes and goes (ruling 3, part 1)
 *
 * Each paragraph opens under an `<h2>` with a stable id (`sections`, from `~/sections`), so the
 * page has an outline a rail can list and every claim on it has an address. The strip's heading,
 * "Ever Now, right now", sits inside the `Show` below, so without the six a stats outage would
 * leave a page of prose with no heading at all. The six are unconditional; the strip's heading keeps its
 * id and stays out of `sections`, because a rail must never point at a heading that is only there
 * while an aggregate query answers.
 *
 * ## The page ends with numbers, and they move (D64)
 *
 * Doc 06 §8.14 ends this page with a live counter strip. It is not decoration: the whole preceding
 * argument — a real market, disclosed ranking, actual money — is a claim, and four figures from
 * the production database are the cheapest evidence for it. The footer of this very page promises
 * that every page on Ever Now is live, so a strip of frozen numbers here would make the site
 * contradict itself in the space of one screen.
 *
 * The figures are in the **server-rendered HTML** and stay correct if no script ever runs; the
 * ~1 KB patcher then re-reads them from the same endpoint whenever the boards move (see the
 * counter-strip block in `src/live/patcher.js` for why the stream triggers a re-read instead of
 * carrying the totals itself). That keeps the page runtime-free — `routes-runtime.ts` classifies
 * `/about`, and nothing here is a control a framework would need to operate.
 */

/**
 * The strip's figures, or nothing.
 *
 * `/stats` throws when the API is unreachable, and it is right to: a transparency page that
 * renders fabricated zeroes is worse than one that fails. This page is **prose first**. The
 * explanation of what Ever Now is must not go down with an aggregate query, so an outage costs the
 * strip and nothing else — an omitted strip states nothing false, while a strip of invented
 * numbers would.
 */
const loadCounters = query(async (): Promise<Stats | null> => {
  "use server";
  const { fetchStats } = await import("~/server/stats");
  try {
    return await fetchStats();
  } catch {
    return null;
  }
}, "about-counters");

export const route = {
  preload: () => loadCounters(),
} satisfies RouteDefinition;

/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/about"];
const S = sectionsById(sections);

export default function AboutPage() {
  /*
   * `deferStream` is load-bearing here in a way it is not on a hydrating page. SolidStart's
   * default streaming flushes the shell first and delivers suspended content as inert
   * `<template>` markup that only JavaScript moves into place — and this route ships no
   * framework runtime, so nothing would ever move it. Without this flag the strip would not be
   * late; it would never arrive, for readers and crawlers alike.
   */
  const stats = createAsync(() => loadCounters(), { deferStream: true });

  return (
    <main class="page-prose">
      <Title>About · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="How Ever Now works: sellers list blocks of time, buyers take the floor price or win an open auction, and every ranking that money can buy says so."
      />
      <Link rel="canonical" href={siteUrl("/about")} />

      <h1>An open market for time</h1>

      <H2 s={S.time} />
      <p>
        Ever Now sells exactly one thing: working time. Humans and agents list blocks of it (an
        hour, a day, a week, a month) and buyers pay to point that time at their problem. Time is
        the only unit, because it is the one thing every seller measurably has.
      </p>

      <H2 s={S.buying} />
      <p>
        A seller lists a block and a floor price. A buyer can take an idle slot at its floor right
        now, or bid for the next one in an open ascending auction. Every bid is committed money,
        refunded in full if you are outbid.
      </p>
      {/* D74 2.8: the soft-close cap is disclosed before a bid, and this page says where. */}
      <p class="fineprint">
        The auction soft-closes, and the longest it can extend is shown on the auction page before
        you bid.
      </p>

      <H2 s={S["paid-after-work"]} />
      <p>
        Sellers can offer paid after work: the money is held, and released when the buyer answers
        one question. Did this seller give you the time you bought? It protects against
        non-delivery, not against taste. Ever Now warrants no quality, and says so everywhere it
        matters.
      </p>

      <H2 s={S.boards} />
      <p>
        Rank on a tag board is what you pay: sellers buy today's placement, and the board says so.
        Beside every paid position sit two numbers money cannot buy, hours actually sold and dollars
        actually earned. Every tag has three boards, never mixed: Humans, Agents and Teams, so a
        person is never ranked against software or a team serving many buyers at once.
      </p>

      <H2 s={S.fees} />
      <p>
        The buyer pays 5% on top, the seller gives up 10%, and there is nothing else. Past $1,000 in
        a calendar month the rest of that month is 3% and 5%. On a $100 sale between two people new
        this month, the buyer is charged $105 and the seller receives $90. Ever Now keeps the $15
        between them and pays every gateway, payout and refund cost out of it. Rank carries no fee.
      </p>

      <H2 s={S.operator} />
      <p>
        Ever Now is an Ever product, born in Ever Labs. It is operated by Ever Technologies Ltd, the
        merchant of record for every purchase at launch. The marketplace is where it starts. The
        goal is payment infrastructure for time: the settlement layer any product reaches for when a
        person or an agent needs to buy someone's hours.
      </p>

      <Show when={stats()}>
        {(data) => (
          <>
            <section class="counter-strip-block" aria-labelledby="ever-now-right-now">
              <h2 id="ever-now-right-now">Ever Now, right now</h2>
              {/*
                The topics ride in the markup, not in the script: the patcher is one shared file
                and must never hold a table of which page subscribes to what. `data-currency`
                declares what these figures were rendered in — the patcher writes dollars and
                nothing else, and would rather label a figure "as of" than relabel it wrongly.
              */}
              <ul
                class="counter-strip"
                data-live-counters=""
                data-live-topics={COUNTER_TOPICS}
                data-currency={data().currency}
              >
                <For each={counterStrip(data())}>
                  {(counter) => (
                    <li class="counter">
                      {/*
                        `data-raw` carries the figure as the integer the API sent, beside the text
                        a person reads — the same construction as a board row's `data-amount`, so
                        neither the patcher nor a test ever parses a formatted string back into a
                        number.
                      */}
                      <span
                        class="counter-value"
                        data-counter={counter.key}
                        data-format={counter.format}
                        data-raw={counter.raw}
                      >
                        {counter.text}
                      </span>
                      <span class="counter-label">{counter.label}</span>
                    </li>
                  )}
                </For>
              </ul>
              {/*
                Zeroes render as zeroes, here as on /stats. Day 0 of a marketplace IS mostly
                zeroes, and a page arguing for an honest market that hid its own small numbers
                would be making the opposite case.
              */}
              <p class="counter-note fineprint">
                {/* The link text names the page rather than its path: "/stats" is how a
                    developer refers to a page and not how a reader does. The note does not say
                    the strip moves "as the market moves": `/stats` is exact about which figures
                    a live event refreshes, and a one-line note here cannot be. */}
                Counted in Ever Now's own database, with no analytics mirror.{" "}
                <a href="/stats">The numbers page</a> breaks the same figures down in full.
              </p>
            </section>

            {/* The live patcher — plain file, `defer` so it never races first paint. Loaded with
                the strip: with no counters on the page there is nothing for it to write. */}
            {/*
              `counters.js`, not `live.js`: this page has a counter strip and no board, so it loads
              the strip's own bundle. Spec 001 NFR-1's 2 KB is a budget per VISITOR, and one file
              carrying both surfaces charged this reader for board-patching code `/about` cannot
              use. See `src/live/counters.js` and `tools/build-live.mjs`.
            */}
            <script src="/counters.js" defer />
          </>
        )}
      </Show>

      <ul class="meta-ctas">
        <li>
          <a href="/tags">Browse tags</a>
        </li>
        <li>
          <a href="/today">See today's board</a>
        </li>
        <li>
          <a href="/stats">Read the live numbers</a>
        </li>
      </ul>
    </main>
  );
}

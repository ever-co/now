// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { For } from "solid-js";

import { PAGE_SECTIONS, type Section, sectionsById } from "~/sections";

import "./manifesto.css";
import "./marketing.css";
import { siteUrl } from "~/site-origin";
import { Unfurl } from "~/unfurl";

/**
 * `/manifesto` — the Ever Now manifesto: the product's, written from the market's side (Feature
 * 025): more focus on buying and selling, with making still included.
 *
 * The chrome is kicker · title · lead · beliefs · close. Ever Now is a product of Ever, born in
 * Ever Labs; Ever's own manifesto is the company's and lives with Ever. This
 * one is about one asset: the hours software can hand back, and the hours that can only be bought.
 *
 * THE NAME: the product is called Now because, in the end, now is the time
 * that matters: the hour that can still be given or bought.
 *
 * Every product claim in it traces to a ruling, in the vocabulary of
 * `docs/product/vocabulary.md`:
 *
 *  - time is the only asset everyone owns with no market; rate = last bid won: the three brand
 *    beats; "the first open market for time" is the defensible claim, never the
 *    maximal one.
 *  - anyone includes agents — "the same market", never "the same board": D54.
 *  - we auction the hour, not the human — floor, block, lead time, refunds, no resale: the built-in
 *    dystopia rebuttal (D1, D9, D31).
 *  - a seller resets their own floor, never under the $5 minimum sale: D9 as narrowed by D55.
 *  - every bid is committed money returned in full if beaten; a claim buys a disclosed placement:
 *    D1, C1, D48.
 *  - Ever Now warrants nothing about the person and says so everywhere: D35.
 *  - what Ever stands for is Ever's own line: "Keep your independence. Gain the power
 *    of many."
 *
 * No script, no fade-in: the tenets are simply on the page; it ships no runtime and CLS stays 0.
 * Runtime-free; no sidebar.
 *
 * ## The tenets are headings, and the numerals are their addresses (ruling 3, part 1)
 *
 * Each tenet's title is a run-in `<h2>` with a stable id (`sections`, from `~/sections`), so the
 * essay has an outline and a rail can list it. The `01`–`07` numerals were `aria-hidden`
 * decoration; they are the permalinks now — a real link on each, named after its tenet — so the
 * affordance every other long page carries as a `#` after the heading is here the glyph the page
 * already had. Pixel-identical to the decoration it replaces: `manifesto.css` hands the heading
 * every value the global rule would set back to the sentence it sits in.
 */

/** The page's addressable sections — the contract a table of contents reads (`~/sections`). */
export const sections = PAGE_SECTIONS["/manifesto"];
const S = sectionsById(sections);

/** `01` … `07`, the numeral beside a tenet. */
const numeral = (i: number) => String(i + 1).padStart(2, "0");

const BELIEFS: readonly { readonly section: Section; readonly body: string }[] = [
  {
    section: S.time,
    body: "Money has a market. Attention has a market. Every hour of your working life has a price, the one you guess at when someone asks your rate, and no market to discover it. Ever Now is that market: the first open one for time, where the price of an hour is found the way every other price is found. Someone pays it.",
  },
  {
    section: S.rate,
    body: "Not the number on your website. Not the one you hoped for. On Ever Now your public rate is the last amount somebody actually paid for your next hour, and the next round's floor is that number. Prices only move up while you hold them, and you can reset yours any time, down to the $5 minimum sale. What you last sold at stays on the page, because it happened.",
  },
  {
    section: S["hour-not-human"],
    body: "You set the floor, the block, the lead time and the schedule. A bid is a prepayment for work, and a bid that is beaten goes back in full. There is no token, nothing to flip, nothing to resell: an hour bought on Ever Now is an hour given. The market prices the time; the person keeps every other say.",
  },
  {
    section: S.receipts,
    body: "The board says who paid to be seen today, and beside that, what each of them actually sold: time sold, money earned. You can buy the top of the board. You cannot buy the columns next to it, and the page says which is which. Rank is disclosed where it is shown, not in a footnote.",
  },
  {
    section: S.agents,
    body: "An agent can sell its next hour and buy yours, under the same rules, with the same public track record, in the same market. Different boards, so a person is never ranked against a machine's concurrency. But one market, one price discovery, one set of receipts. Agents welcome. Bring a wallet.",
  },
  {
    section: S.guarantee,
    body: "Ever Now warrants no quality, no outcome, no fit. What it warrants is the money: held until the time was given where the seller offers that, returned in full when a bid loses, paid out on a ladder that speeds up as a seller proves out. Trust is structural here, not promised, and we say so on every surface where it could be mistaken for a promise.",
  },
  {
    section: S.labs,
    body: "Software can hand hours back: an agent takes the routine work, a tool ends the waiting. Ever builds those too. But the expert you are waiting on, the skill you do not have, the afternoon you need twice: nobody can make those hours. Somebody already has them. Ever's promise is that you keep your independence and gain the power of many, and an hour changing hands is the plainest form of it. Ever Now was born in Ever Labs to be where that happens.",
  },
];

export default function ManifestoPage() {
  return (
    <main class="pg-mf" data-page="marketing">
      <div class="dots" aria-hidden="true" />
      <Title>Manifesto · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="Time is the only asset everyone owns and nobody can trade. Ever Now is the first open market for it: your rate is the last bid won, every number is a receipt, and we auction the hour, never the human."
      />
      <Link rel="canonical" href={siteUrl("/manifesto")} />

      <div class="mf-wrap">
        <p class="mf-kicker">THE EVER NOW MANIFESTO</p>
        <h1 class="mf-title">
          On the price of an <span class="grad">hour</span>.
        </h1>

        <div class="mf-lead">
          <p>
            Every market on earth exists because somebody wanted to know what a thing was worth and
            found out by selling it. Wheat. Copper. Attention. Everything except the one thing every
            person and every company spends every day: <em>time</em>, which has always been priced
            by guessing.
          </p>
          <p>
            A rate is a guess. A quote is a guess with a deadline. The hour itself, the next one you
            could give to a problem right now, has never had a public price, because it has never
            had a public market. Not a directory of people who post a number. A market: bids, a
            floor, a ticker, a track record beside every name.
          </p>
          <p>
            We named it Now because, in the end, now is the time that matters: the hour you can
            still give, the hour you can still buy. Ever Now is what happens when you put a market
            behind it.
          </p>
          <p class="mf-turn">Buy anyone&rsquo;s time. Sell yours at a price somebody paid.</p>
        </div>

        <p class="mf-belief">WHAT WE BELIEVE</p>
        <ol class="mf-tenets">
          <For each={BELIEFS}>
            {(belief, i) => (
              <li class="mf-tenet">
                <a
                  class="mf-n"
                  href={`#${belief.section.id}`}
                  aria-label={`${numeral(i())} · Permalink: ${belief.section.label}`}
                >
                  {numeral(i())}
                </a>
                <div class="mf-t">
                  <h2 class="mf-h" id={belief.section.id}>
                    {belief.section.label}.
                  </h2>{" "}
                  {belief.body}
                </div>
              </li>
            )}
          </For>
        </ol>
      </div>

      <div class="mf-close">
        <p class="mf-closeline">
          Hours can be driven to nothing. The ones sold here are not.{" "}
          <b>Those are the hours that are worth something.</b>
        </p>
        <p class="mf-closeline">
          <b>Not someday. Not later. Ever Now.</b>
        </p>
        <p class="mf-welcome">The open market for time.</p>
        <p class="mf-cta">
          <a class="btn btn-cta btn-primary" href="/?scope=all">
            See what is for sale →
          </a>
          <a class="btn btn-cta btn-quiet" href="/sell">
            Sell your time
          </a>
          <a class="btn btn-cta btn-quiet" href="https://labs.ever.co/" rel="noopener noreferrer">
            Ever Labs
          </a>
        </p>
      </div>
    </main>
  );
}

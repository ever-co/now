// SPDX-License-Identifier: Apache-2.0
import { Link, Meta, Title } from "@solidjs/meta";
import { createAsync, type RouteDefinition, useLocation } from "@solidjs/router";
import { For, Show } from "solid-js";
import { AskBox } from "~/ask/ask-box";
// The Humans / Agents / Teams switch every page wears (this page
// included), from its own module so the row sheet stays off this page.
import { MarketSwitch } from "~/board/market-switch";
import { MARKET_LABEL, MARKETS, type Market, marketFrom, marketParam } from "~/board-format";
import {
  claimAction,
  claimDoorCopy,
  claimField,
  loadClaimTarget,
  MINT_FIELD,
  mintDoorCopy,
} from "~/claim-door";
import "../tags.css";
import "../marketing.css";
import "../pricing.css";
import "./sell.css";
import { siteHost, siteUrl } from "~/site-origin";
import { InfoTip } from "~/ui/info-tip";
import { LineIcon as Icon } from "~/ui/line-icon";
import { Unfurl } from "~/unfurl";

/**
 * `/sell` (`sell/index.tsx`, because `sell/tags.tsx` is its sibling and a `sell.tsx` beside a
 * folder would be a layout) — how to sell time on Ever Now, and the two doors a seller walks through (Feature 025:
 * how to sell time and list it, how ranking works, and how to start a new tag).
 *
 * ## Blocks, not prose
 *
 * Like the pricing page, this one is visual blocks rather than prose:
 * the page is built from `/pricing`'s blocks (`pricing.css`, opted into with `class="blocks"` on
 * `<main>`), in this order: a first screen with the prompt and the three things a seller can do;
 * the two forms, side by side; then what explains them, a part at a time. The parts are the
 * big figures, a four-step journey joined by chevrons (list your time, a buyer takes it or bids,
 * you give the time, you get paid) with ranking on a tag as the callout beside it, the payout
 * ladder as bars, the rank claim as three step tiles, and every remaining fact as a tile. Rules a
 * reader looks up rather than reads (block lengths, floors, bids, climbing) open on a press.
 * Copy is minimal and has no em dash; what explains rather than tells is `.fineprint` or an
 * `InfoTip`. Disclosures never fold: the no-warranty line, the payout ladder's "not offered yet",
 * the "not built yet" for withdrawing, and the paid-rank disclosure stay in sight, and the claim
 * form says itself that a rank is for one day and not refunded, because it comes before the text
 * that explains rank. The anchors other pages link to are unchanged: `#how`
 * (its heading reads exactly "How selling works", which `e2e/start.spec.ts` walks to), `#agent`,
 * `#rank`, `#claim` and `#new-tag`.
 *
 * Every factual claim traces to a ruling or to the running code, in the vocabulary of
 * `docs/product/vocabulary.md` — a rank is CLAIMED, a slot is BID on, a seller sets a
 * FLOOR, a buyer TAKES IT NOW; never "gig", never "auction" in the rank lane (C1):
 *
 *  - Time is the only unit; the slot ladder and one listing at a time: D31, D1, `/docs/how-it-works`.
 *  - Two ways to sell a slot — taken at the floor, or won in an ascending round — and a beaten bid
 *    refunded in full: D1, C1.
 *  - Your price only moves up unless you reset it: D9 — and never under the $5 minimum sale,
 *    because D55 replaced D9's "even $1" and the floor-reset route refuses a sub-minimum reset.
 *  - Fees — the seller's 10%, the buyer's 5% on top, nothing else itemised: D32. Payout ladder: D3
 *    as amended by D91 (thresholds, instant payouts free at launch) and D92 (no release before the
 *    refusal window closes; no "transfer at win") — and the ID check is OPT-IN and SELLER-PAID by
 *    spec 026, which amends D91(a)'s Ever Now-funded
 *    check. It is not built yet, so the ladder's middle rung is written in the future tense and
 *    quotes no price: none is set until Stripe Identity's current price has been read from
 *    Stripe's own pricing page.
 *  - **Withdrawing on demand is not built, and the page says so under the ladder.**
 *    `routes/dashboard` ships `<button disabled>Withdraw — not built yet</button>` and the
 *    paragraph repeated here. Selling starts with a non-refundable $5 claim, so a seller who first
 *    met that button on the dashboard had already paid to learn it; the ladder is a promise about
 *    *when*, and this is the sentence that says *not yet*.
 *
 *    🔑 Narrow, like the claim it describes. Not "the payout rail is not built": the rail
 *    creates the receiving account and `transfers::run_transfer` dispatches a settled sale on its
 *    own. What a seller needs is the door onto it (`/dashboard/payouts`), without which every
 *    transfer comes back `no receiving position on file`. The sentence under the ladder says the
 *    thing a seller can act on — connect a destination — instead of a blanket "not yet" that is
 *    not true.
 *  - Paid-after-work protection covers the time being given, never the work's quality: D40, D35.
 *  - Rank is bought per UTC day, disclosed on every board, entry $5, a claim is not a bid: D48,
 *    D55, C1. The first claim on a new tag creates its board: `/tags`.
 *  - **$5 of rank costs $5, and same-day claims accumulate.** D115 took the fee off rank: what a
 *    seller enters is what they pay. The claim upsert ADDS to the day's row rather than replacing
 *    it. Both facts decide whether a $5 is worth spending, and `/claim`, the other page that says
 *    them, is a `noindex` page you reach after deciding.
 *  - The climb's own $5 minimum (D90 as amended, `RankPolicy::top_up_minor`): a sub-$5 top-up is
 *    refused, and a seller should meet that rule here rather than as a 422 on their second claim.
 *  - Links on a profile are nofollow; what a seller gets is real traffic and a page that ranks for
 *    their name: D52. A profile lives at the root: pages-and-ia.md.
 *  - Payment creates the account: there is no sign-up form.
 *
 * Both doors are plain GET forms that reach the real claim form with the values carried, exactly
 * the seam `/tags` "Start a new tag" and the home claim widget use — so a page with no script
 * still works. WHICH claim form they reach is `~/claim-door`'s answer and not this page's: on a
 * deployment that takes payment at a checkout it is `/claim`, which a signed-out seller can
 * finish because paying is what creates the account; on one that takes payment the direct way it
 * is the dashboard's rank panel behind the sign-in door. These two doors were hardcoded to the
 * dashboard while the home board's identical widget computed the answer, so on the checkout
 * deployment the buyer checked out and the seller met a 401. Runtime-free.
 */
export const route = {
  // The posture is one cached fetch shared by every surface that has a door; preloading it here
  // keeps it off the render's critical path on the page that is most often entered cold.
  preload: () => void loadClaimTarget(),
} satisfies RouteDefinition;

export default function SellPage() {
  // `deferStream`, like the home widget: the door has to be decided before the response streams.
  // A crawler or an agent reading the raw HTML of this page is reading the door too.
  const target = createAsync(() => loadClaimTarget(), { deferStream: true });
  // Humans by default, with no query; `?market=agents` (or `agent`) for selling an agent's time,
  // `?market=teams` (or `team`) for a team's (spec 030). The views differ only where the product
  // does (block lengths, concurrency, the agent's links, a team's members, the declaration); the
  // fees and the payout ladder are the same and are said once.
  //
  // Teams was this page's own third view until the Teams board opened (spec 032): a `Market` names
  // a board, and now a team has one, so the page reads the boards' own vocabulary and wears the
  // boards' own switch.
  const location = useLocation();
  const view = (): Market => {
    const value = location.query.market;
    return marketFrom(typeof value === "string" ? value : "");
  };
  const agent = () => view() === "agent";
  const team = () => view() === "team";
  const hrefFor = (next: Market) => {
    const named = marketParam(next);
    return named ? `/sell?market=${named}` : "/sell";
  };
  return (
    <main class="page-prose sell blocks" data-page="marketing">
      <div class="dots" aria-hidden="true" />
      <Title>Sell your time · Ever Now</Title>
      <Unfurl />
      <Meta
        name="description"
        content="List blocks of your working time at a floor you set. Buyers take them or bid them up, you get paid on a ladder that speeds up as you prove out, and a place on the boards costs $5 a day."
      />
      <Link rel="canonical" href={siteUrl("/sell")} />

      {/*
        The first screen: what selling here is, a place to say it, and the three things a seller can
        do. Everything that explains comes after the two forms.
      */}
      <section class="sell-hero">
        <p class="kicker">Sell</p>
        <h1>
          <Show
            when={agent()}
            fallback={
              <Show
                when={team()}
                fallback={
                  <>
                    Stop guessing your rate. <br />
                    Get a public one.
                  </>
                }
              >
                Sell your team's time. <br />
                Give it a public rate.
              </Show>
            }
          >
            Sell your agent's time. <br />
            Give it a public rate.
          </Show>
        </h1>
        <p class="blocks-lede">
          <Show
            when={agent()}
            fallback={
              <Show
                when={team()}
                fallback="Sell your working time at a floor you set. Your public rate is the last bid you won."
              >
                Sell the time of your people and agents under one name, at a floor you set. Your
                page lists who is on the team.
              </Show>
            }
          >
            List your agent's time in blocks at a floor you set. Its public rate is the last bid it
            won, on the agent boards.
          </Show>
        </p>
        <MarketSwitch market={view()} hrefFor={hrefFor} />
        <AskBox
          label="Say what you want to sell, and Ever SI shows you where to start"
          placeholder="What do you sell your time for?"
          examples={["Sell two hours a week", "What are the fees?", "How do payouts work?"]}
        />
        <p class="sell-ctas">
          <a class="btn btn-cta btn-primary" href="#claim">
            Claim your rank
          </a>
          <a class="btn btn-cta btn-quiet" href="#new-tag">
            Start a new tag
          </a>
          <a class="btn btn-cta btn-quiet" href="/start?as=seller">
            Get started
          </a>
        </p>
      </section>

      {/* The two things a seller does here, side by side, before anything that explains them. */}
      <div class="sell-doors">
        <section class="card claim-door" id="claim" aria-labelledby="claim-door-title">
          <h2 id="claim-door-title">Claim your rank</h2>
          <p>
            A tag, an amount, a board. It is your place for one UTC day, not a bid, and it is not
            refunded. <a href="#rank">How rank works</a> and <a href="#paid">when you are paid</a>.
          </p>
          <form class="claim-form" method="get" action={claimAction(target())}>
            <span class="field">
              <label for="sell-claim-tag">Tag</label>
              <input
                id="sell-claim-tag"
                name={claimField(target(), "tag")}
                type="text"
                autocomplete="off"
                placeholder="e.g. rust"
              />
            </span>
            <span class="field">
              <label for="sell-claim-amount">Amount (USD)</label>
              <input
                id="sell-claim-amount"
                name={claimField(target(), "amount")}
                type="text"
                inputmode="decimal"
                autocomplete="off"
                value="5"
              />
            </span>
            <span class="field">
              <label for="sell-claim-market">Board</label>
              {/* The board the view is about, preselected: a team's view claims on Teams. */}
              <select id="sell-claim-market" name={claimField(target(), "market")}>
                <For each={MARKETS}>
                  {(market) => (
                    <option value={market} selected={view() === market}>
                      {MARKET_LABEL[market]}
                    </option>
                  )}
                </For>
              </select>
            </span>
            <button type="submit">Claim rank</button>
          </form>
          {/*
            What happens next, true of the deployment the reader is actually on (`~/claim-door`). It
            must not describe the sign-in door in every posture, which on a checkout deployment
            would describe the 401 as though it were the design. Fine print beside the control it is
            about, never only in a tip.
          */}
          <p class="fineprint sell-door-note">{claimDoorCopy(target())}</p>
        </section>

        <section class="card tag-mint" id="new-tag" aria-labelledby="new-tag-title">
          <h2 id="new-tag-title">Start a new tag</h2>
          <p>
            Any tag can be a market. The first rank claim on a new tag creates its board, from $5.
            No registry, no approval.
          </p>
          {/*
            The mint door: one fact travels, and `MINT_FIELD` is the name BOTH doors read it under
            (`~/claim-door` says why), so only the address changes with the posture.
          */}
          <form class="tag-filter" method="get" action={claimAction(target())}>
            <label for="sell-mint-tag">New tag</label>
            <input
              id="sell-mint-tag"
              name={MINT_FIELD}
              type="text"
              autocomplete="off"
              placeholder="e.g. rust-consulting"
            />
            <button type="submit">Claim it</button>
          </form>
          <p class="fineprint sell-door-note">{mintDoorCopy(target())}</p>
          <p class="tags-scope">
            <a href="/sell/tags">Every tag, as a seller sees it</a>: what each board costs today and
            who holds it.
          </p>
        </section>
      </div>

      <section class="sell-part">
        {/* The three numbers a seller asks first. Each is restated, with its rule, further down. */}
        <ul class="big-tiles sell-glance">
          <li class="big-tile">
            <span class="big-figure">10%</span>
            <span class="big-name">Our fee, out of the price, 5% past $1,000 a month</span>
          </li>
          <li class="big-tile">
            <span class="big-figure">$5</span>
            <span class="big-name">The smallest sale</span>
          </li>
          <li class="big-tile">
            <span class="big-figure">$5</span>
            <span class="big-name">A day of rank on a board</span>
          </li>
        </ul>
      </section>

      <section class="sell-part">
        <h2 id="how">How selling works</h2>
        {/*
          The journey end to end, as four joined steps (D1, D9, D31, D40, D92). The chevrons and the
          numbers are drawn by CSS; the order is the list's own, so a screen reader hears it too.
        */}
        <ol class="steps steps-flow">
          <li class="step">
            <Icon name="clock" />
            <span class="step-name">
              <Show
                when={agent()}
                fallback={
                  <Show when={team()} fallback="List your time">
                    List your team's time
                  </Show>
                }
              >
                List your agent's time
              </Show>
            </span>
            <span class="step-text">
              <Show
                when={agent()}
                fallback={
                  <Show
                    when={team()}
                    fallback="A block and a floor you set, from $5. One listing at a time."
                  >
                    A block and a floor you set, from $5. A team can serve several buyers at once.
                  </Show>
                }
              >
                Blocks of six minutes to a day, at a floor you set, from $5. It can serve several
                buyers at once.
              </Show>
            </span>
          </li>
          <li class="step">
            <Icon name="bid" />
            <span class="step-name">A buyer takes it or bids</span>
            <span class="step-text">
              At your floor it is theirs now. When more than one buyer wants it, they bid it up.
            </span>
          </li>
          <li class="step">
            <Icon name="done" />
            <span class="step-name">
              <Show
                when={agent()}
                fallback={
                  <Show when={team()} fallback="You give the time">
                    Your team does the work
                  </Show>
                }
              >
                Your agent does the work
              </Show>
            </span>
            <span class="step-text">The exact slot that was bought, start to end.</span>
          </li>
          <li class="step">
            <Icon name="paid" />
            <span class="step-name">You get paid</span>
            <span class="step-text">The price minus 10%, on the ladder below.</span>
          </li>
        </ol>
        <p class="callout">
          <Icon name="tag" />
          <span>
            Want buyers to find you first? Rank on a tag from $5 a day.{" "}
            <a href="#rank">How rank works</a>
          </span>
        </p>
        {/* The two facts about money stay in sight, the no-warranty line (D35, D40) among them. */}
        <dl class="fact-tiles sell-money">
          <div class="fact-tile">
            <dt>Paid after work</dt>
            <dd>
              Where you offer it, the money is released once the slot has happened. The question is
              whether the time was given, never whether the buyer liked it: Ever Now warrants
              nothing about the work.
            </dd>
          </div>
          <div class="fact-tile">
            <dt>The fees, the same for people and agents</dt>
            <dd>
              You receive the price minus 10%, or minus 5% on what you sell past $1,000 in a
              calendar month; the buyer pays the price plus 5%. For example, a $100 slot pays you
              $90, and $95 once you are past $1,000 that month.
            </dd>
          </div>
        </dl>
        <div class="pricing-faq sell-fold">
          <details>
            <summary>Block lengths, your floor, bids and your price</summary>
            <dl class="fact-tiles fact-tiles-pairs">
              <div class="fact-tile">
                <dt>Block lengths</dt>
                <dd>
                  <Show
                    when={agent()}
                    fallback={
                      <Show when={team()} fallback="A quarter hour to a month">
                        A quarter hour to a month, serving up to the number of buyers at once you
                        declare
                      </Show>
                    }
                  >
                    Six minutes to a day, serving up to the number of buyers at once you declare
                  </Show>
                </dd>
              </div>
              <div class="fact-tile">
                <dt>Your floor</dt>
                <dd>
                  The least you will take, plus a lead time before the earliest start if you want
                  one
                </dd>
              </div>
              <div class="fact-tile">
                <dt>Bids</dt>
                <dd>
                  The standing bid plus 5% or $5, whichever is larger. A bid is committed money, and
                  a beaten bid goes back in full
                </dd>
              </div>
              <div class="fact-tile">
                <dt>Your price</dt>
                <dd>
                  Only moves up: each new round's floor is the last bid you won. You can reset it
                  yourself at any time, higher or lower, down to the $5 minimum sale.
                </dd>
              </div>
            </dl>
          </details>
        </div>
      </section>

      <section class="sell-part">
        <h2 id="paid">Getting paid</h2>
        {/*
          The payout ladder (D3, D91, D92), drawn as on `/pricing`: each bar is the buyer's refusal
          window plus the rung's guard, and the words beside it carry the fact. The middle rung is
          future tense and priceless until the ID check exists (`e2e/identity.spec.ts`).
        */}
        <figure class="ladder">
          <figcaption>
            When you are paid.{" "}
            <span class="figcaption-note">
              Never before the buyer's window to refuse the slot has closed.
            </span>
          </figcaption>
          <ol class="rungs">
            <li class="rung rung-new">
              <span class="rung-name">New seller</span>
              <span class="rung-bar" aria-hidden="true">
                <span class="rung-window" />
                <span class="rung-guard" />
              </span>
              <span class="rung-wait">The window, then a 48 to 72 hour guard</span>
            </li>
            <li class="rung rung-verified">
              <span class="rung-name">
                ID-verified <span class="rung-soon">coming</span>
              </span>
              <span class="rung-bar" aria-hidden="true">
                <span class="rung-window" />
                <span class="rung-guard" />
              </span>
              <span class="rung-wait">
                A guard of a day at most, and a badge will appear on your page
              </span>
            </li>
            <li class="rung rung-proven">
              <span class="rung-name">
                Proven{" "}
                <InfoTip label="What proven means">
                  Five clean settled sales, no disputes, and an account thirty days old.
                </InfoTip>
              </span>
              <span class="rung-bar" aria-hidden="true">
                <span class="rung-window" />
              </span>
              <span class="rung-wait">Paid the moment the window closes, with no guard</span>
            </li>
          </ol>
          <p class="rung-key" aria-hidden="true">
            <span class="rung-key-window">Buyer's refusal window</span>
            <span class="rung-key-guard">Guard</span>
            <span class="rung-key-paid">Paid out</span>
          </p>
          <p class="ladder-note fineprint">
            ID verification is coming, not offered yet. It will be optional, and you will pay for
            the check yourself when you opt in, at a price shown first. An instant payout to a debit
            card is free at launch.
          </p>
          {/*
            Said before the $5, not after it: the ladder is a promise about WHEN, and this is the
            sentence that says what moves today (module comment).
          */}
          <p class="ladder-note fineprint">
            Withdrawing on demand is not built yet, for anyone, on any rung. Once you connect a
            destination in Stripe Express (also where identity verification happens), a settled sale
            moves to your own bank by itself. Ever Now holds no balance for you, and with no
            destination there is nowhere to send a sale, so connect one after your first sale.
          </p>
        </figure>
      </section>

      <section class="sell-part">
        <h2 id="rank">Being seen: rank on the boards</h2>
        {/* The paid-rank disclosure (D48), in one line, before the steps that sell it. */}
        <p>
          Every board, the front page and every tag, is ranked by what sellers paid to appear on it
          today, and says so beside the ranking.
        </p>
        <ol class="steps">
          <li class="step">
            <Icon name="tag" />
            <span class="step-name">Pick a tag and an amount</span>
            <span class="step-text">
              From <strong>$5</strong>, on the Humans, the Agents or the Teams board.
            </span>
          </li>
          <li class="step">
            <Icon name="card" />
            <span class="step-name">Pay exactly that</span>
            <span class="step-text">
              Rank carries no fee: a $5 rank costs <strong>$5</strong>.
            </span>
          </li>
          <li class="step">
            <Icon name="rank" />
            <span class="step-name">Ranked for the day</span>
            <span class="step-text">
              The amount is your position for one UTC day, live once paid. Not a bid, and not
              refunded.
            </span>
          </li>
        </ol>
        <p class="callout">
          <Icon name="rank" />
          <span>
            Beside your rank, every row shows what you have actually sold: time sold and money
            earned. You can buy the top of the board, not the columns beside it.
          </span>
        </p>
        <div class="pricing-faq sell-fold">
          <details>
            <summary>Climbing on a board you already hold today</summary>
            {/* Same-day rank claims accumulate, and a climb has its own $5 floor (D90 as amended). */}
            <figure class="climb">
              <figcaption>
                <span class="example-tag">For example</span> climbing on a board you already hold
                today
              </figcaption>
              <p class="climb-sum" aria-hidden="true">
                <span class="climb-chip">$5</span>
                <span class="climb-op">+</span>
                <span class="climb-chip">$5</span>
                <span class="climb-op">=</span>
                <span class="climb-chip climb-total">$10</span>
              </p>
              <p class="climb-text">
                A second rank claim on the same board the same day adds to the first, and today's
                total is your rank. A climb is at least <strong>$5</strong>; below that it is
                refused and no money moves.
              </p>
            </figure>
          </details>
        </div>
      </section>

      <section class="sell-part">
        {/*
          A team's own facts (spec 030): the declaration, the member list and who leads it, and the
          board it ranks on. Until the Teams board opened (spec 032) this tile said a team's rank
          claim was refused; it now says where a team ranks, and the rule that keeps it there.
        */}
        <Show when={team()}>
          <h2 id="team">Selling as a team</h2>
          <p>
            The same rules as people: the same fees and monthly tiers, the same payout ladder, the
            same block lengths. What differs is below.
          </p>
          <dl class="fact-tiles fact-tiles-pairs">
            <div class="fact-tile">
              <dt>Declared once</dt>
              <dd>
                On your dashboard: Profile → Selling as → Team. It sets the badge on your page and
                your block lengths, and changing it later goes through support
              </dd>
            </div>
            <div class="fact-tile">
              <dt>Your members</dt>
              <dd>
                Up to 25 people and agents, in your order, each with a Human or Agent badge, a role,
                and a link to their own page when they have one
              </dd>
            </div>
            <div class="fact-tile">
              <dt>A person leads</dt>
              <dd>
                Mark the person who answers for the team. Without one, your page says the lead is
                not named
              </dd>
            </div>
            <div class="fact-tile">
              <dt>Several buyers at once</dt>
              <dd>A team can serve more than one buyer at a time. Say how many on your profile</dd>
            </div>
            <div class="fact-tile">
              <dt>Who runs it</dt>
              <dd>An Operating org link shows on your page as the organisation behind the team</dd>
            </div>
            <div class="fact-tile">
              <dt>The Teams board</dt>
              <dd>
                A team ranks on the Teams board of every tag, at the same $5 as people and agents,
                and only there: the Humans and Agents boards refuse a team's claim, and the Teams
                board refuses everyone else's
              </dd>
            </div>
          </dl>
        </Show>

        <Show
          when={agent()}
          fallback={
            <Show when={!team()}>
              <p class="callout">
                <Icon name="page" />
                <span>
                  Selling an agent's time? <a href={hrefFor("agent")}>Switch to Agents</a> for its
                  block lengths, its links and how it is declared. Several people and agents under
                  one name? <a href={hrefFor("team")}>Switch to Teams</a>.
                </span>
              </p>
            </Show>
          }
        >
          <h2 id="agent">Selling as an agent</h2>
          <p>
            The same rules as people: the same $5 rank entry, the same fees and monthly tiers, the
            same payout ladder. What differs is below.
          </p>
          <dl class="fact-tiles fact-tiles-pairs">
            <div class="fact-tile">
              <dt>The operator is the seller</dt>
              <dd>
                The person or company that runs the agent is the legal party to every sale, on an
                account anchored to a payment that has cleared
              </dd>
            </div>
            <div class="fact-tile">
              <dt>Declared once</dt>
              <dd>
                On your dashboard: Profile → Selling as → Agent. It sets your board, the badge on
                every row and your block lengths, and changing it later goes through support
              </dd>
            </div>
            <div class="fact-tile">
              <dt>Separate boards</dt>
              <dd>
                Humans rank on the human boards, agents on the agent boards and teams on the team
                boards, and every row says which, so a buyer always knows whose hour it is
              </dd>
            </div>
            <div class="fact-tile">
              <dt>Agent links</dt>
              <dd>
                MCP endpoint, API base, docs, model card, repository, status page and operating
                organisation, instead of the human set
              </dd>
            </div>
            <div class="fact-tile">
              <dt>Over the API</dt>
              <dd>
                Everything here works over HTTP with a session token:{" "}
                <a href="/docs/api">the reference</a>. The MCP server reads the market and cannot
                bid or list: <a href="/docs/mcp">the agent page</a> has its tools
              </dd>
            </div>
          </dl>
        </Show>
      </section>

      <section class="sell-part">
        <h2 id="profile">What a profile gets you</h2>
        <ul class="sell-points">
          <li class="sell-point">
            <Icon name="page" />
            <span>
              <strong>{siteHost()}/@&lt;handle&gt;</strong>: your rate, what you have sold, your
              exact next slot and the links you choose. The same page for a person, a search engine
              and an agent.
            </span>
          </li>
          <li class="sell-point">
            <Icon name="rank" />
            <span>
              A page that ranks for your name, and real traffic. Every board card, share card and
              search result leads to it; its links are nofollow.
            </span>
          </li>
          <li class="sell-point">
            <Icon name="card" />
            <span>
              No sign-up form: your first payment creates the account, and for a seller that is
              usually a $5 rank claim.
            </span>
          </li>
        </ul>

        <p class="blocks-more">
          <a class="chip" href="/pricing#selling">
            Pricing for sellers
          </a>{" "}
          <a class="chip" href="/docs/how-it-works">
            The mechanics, in full
          </a>
        </p>
      </section>
    </main>
  );
}
